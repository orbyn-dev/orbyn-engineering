import { useLayoutEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Ellipsis } from "lucide-react";
import { ApiFailure } from "../../../api/client";
import { Menu } from "../../../ui/Menu";
import { HarnessKeyAction } from "./credentials/HarnessKeyAction";
import type { HarnessSecretUpdate, ManagedProviderProfile, UpsertProfileSpec } from "../../../api/endpoints/harness";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { NativeButton, NativeSelect, StatusPill } from "../../../ui/native";
import { HarnessSetupForm, type HarnessSetupDraft } from "./HarnessSetupForm";
import {
  PROTOCOL_LABELS,
  getProfileModels,
  isProfileUsable,
  modelProof,
  resolveHarnessProfileBrand,
} from "./harnessPresets";

export type ProbeKind = "connection" | "text" | "tools";

export interface ProbeFeedback {
  tone: "ok" | "info" | "err";
  summary: string;
}

export interface HarnessProfileCardProps {
  localStore: boolean;
  profile: ManagedProviderProfile;
  existingProfileIds: readonly string[];
  draft?: HarnessSetupDraft;
  isEditing: boolean;
  isProbing: boolean;
  anyProbing: boolean;
  isBusy: boolean;
  saving: boolean;
  offline: boolean;
  onDraftChange?(draft: HarnessSetupDraft | null): void;
  feedback?: ProbeFeedback & { profile: ManagedProviderProfile; model: string };
  onStartEdit(): void;
  onCancelEdit(): void;
  onSaveEdit(spec: UpsertProfileSpec): Promise<void>;
  onReplaceSecret(profileId: string, apiKey: HarnessSecretUpdate): Promise<void>;
  onProbe(profile: ManagedProviderProfile, model: string, kind: ProbeKind): Promise<void>;
  onStopProbe(): void;
  onRetry(): void;
  onInlineRevokeKey(profile: ManagedProviderProfile): Promise<void>;
  onRequestDelete(profile: ManagedProviderProfile): void;
}

function credentialState(profile: ManagedProviderProfile) {
  const status = profile.credential_status;
  if (profile.auth_mode === "none_local_trusted") return { label: "No key required" };
  if (status === "unavailable" || status === "damaged") {
    const external = profile.credential_ref && !profile.credential_ref.startsWith("harness:");
    return { label: external ? "Check access to the external credential and retry."
      : status === "damaged" ? "Damaged auth.json. Restore a valid copy and retry."
      : "Can’t read auth.json. Restore private access and retry.", action: "Retry" };
  }
  if (profile.credential_revoked) return { label: "Key revoked", action: "Replace key" };
  if (profile.verification === "restricted") return { label: "Key rejected", action: "Replace key" };
  if (status === "revoked") return { label: "Key revoked", action: "Replace key" };
  if (status === "binding_mismatch") return { label: "Endpoint changed", action: "Review destination" };
  if (status === "legacy") return { label: "Key needed", action: "Enter key" };
  if (!profile.has_credential) return { label: "No saved key", action: "Add API key" };
  return { label: profile.verification === "configured" ? "Key saved" : "Connected" };
}

export function HarnessProfileCard({
  localStore,
  profile,
  existingProfileIds,
  draft,
  isEditing,
  isProbing,
  anyProbing,
  isBusy,
  saving,
  offline,
  onDraftChange,
  feedback,
  onStartEdit,
  onCancelEdit,
  onSaveEdit,
  onReplaceSecret,
  onProbe,
  onStopProbe,
  onRetry,
  onInlineRevokeKey,
  onRequestDelete,
}: HarnessProfileCardProps) {
  const brand = resolveHarnessProfileBrand(profile);
  const keyState = credentialState(profile);
  const [menu, setMenu] = useState<{ x: number; y: number; trigger: HTMLElement }>();
  const models = getProfileModels(profile);
  const usable = isProfileUsable(profile);
  const [selection, setSelection] = useState(profile.model_id);
  const [pending, setPending] = useState<{ profile: ManagedProviderProfile; model: string; kind: "tools" | "text" }>();
  const editButtonRef = useRef<HTMLButtonElement | null>(null);
  const wasEditingRef = useRef(isEditing);
  const pendingFocusReturnRef = useRef(false);
  useLayoutEffect(() => {
    const wasEditing = wasEditingRef.current;
    wasEditingRef.current = isEditing;
    if (isEditing) {
      pendingFocusReturnRef.current = false;
      return;
    }
    if (wasEditing) pendingFocusReturnRef.current = true;
    if (!pendingFocusReturnRef.current) return;
    const active = document.activeElement;
    const droppedToBody = !active || active === document.body || active === document.documentElement;
    if (!droppedToBody) {
      pendingFocusReturnRef.current = false;
      return;
    }
    if (editButtonRef.current?.isConnected && !editButtonRef.current.disabled) {
      pendingFocusReturnRef.current = false;
      editButtonRef.current.focus();
    }
  }, [isEditing, offline, isBusy, isProbing, saving]);
  const model = models.includes(selection) ? selection : profile.model_id;
  const { verification, unsupported } = modelProof(profile, model);
  const needsUpgrade = typeof profile.probe_generation !== "string";
  const disabled = needsUpgrade || offline || isBusy || anyProbing || isEditing || !usable || saving;
  const locked = offline || isBusy || isProbing || saving;
  const showTests = usable && !needsUpgrade && !keyState.action;
  const showLegacy = localStore && usable && profile.credential_status === "available" && profile.legacy_key_possible
    && profile.credential_ref === `harness:${profile.profile_id}/API_KEY`;
  const more = `More actions for ${profile.name}`;

  return (
    <article className="oh-card oh-profile-card" aria-label={`API provider ${profile.name}`}>
      <div className="oh-profile-head">
        <div className="oh-profile-id">
          <ProviderLogo provider={brand} size={20} decorative />
          <h3 className="oh-profile-name">{profile.name}</h3>
        </div>
        <NativeButton ref={editButtonRef} size="sm" variant="ghost" type="button"
          aria-label={isEditing ? `Close edit for ${profile.name}` : `Edit ${profile.name}`}
          disabled={offline || isBusy || isProbing || saving} aria-expanded={isEditing}
          onClick={isEditing ? onCancelEdit : onStartEdit}>
          {isEditing ? "Close edit" : "Edit"}
        </NativeButton>
        <button className="oh-icon-btn" type="button" aria-label={more} disabled={locked}
          aria-haspopup="menu" aria-expanded={!!menu} onClick={({ currentTarget }) => {
            const { left, bottom } = currentTarget.getBoundingClientRect();
            setMenu({ x: left, y: bottom, trigger: currentTarget });
          }}>
          <Ellipsis size={16} aria-hidden />
        </button>
        {menu && <Menu {...menu} label={more} onClose={() => setMenu(undefined)} items={[{
          label: `Delete provider ${profile.name}`, content: "Delete provider", destructive: true,
          disabled: locked, onSelect: () => onRequestDelete(profile),
        }]} />}
      </div>
      <div className="oh-profile-meta">
        <span>Default · {profile.model_id} · {models.length} {models.length === 1 ? "model" : "models"}</span>
        <div className="oh-action-cluster">
          <span role="status">{keyState.label}</span>
          {isProbing ? (
            <NativeButton size="sm" type="button" aria-label={`Stop test for ${profile.name}`} onClick={onStopProbe}>Stop test</NativeButton>
          ) : keyState.action ? (
            !isEditing && <NativeButton size="sm" type="button" aria-label={`${keyState.action} for ${profile.name}`}
              disabled={locked || anyProbing} onClick={keyState.action === "Retry" ? onRetry : onStartEdit}>
              {keyState.action}
            </NativeButton>
          ) : showTests && (
            <NativeButton size="sm" type="button" aria-label={`Test connection for ${profile.name}`}
              disabled={disabled} onClick={() => void onProbe(profile, model, "connection")}>Test connection</NativeButton>
          )}
        </div>
      </div>
      {needsUpgrade && usable && <p className="oh-field-hint">Update the Orbyn service to test individual models.</p>}
      {feedback?.profile === profile && feedback.model === model && (
        <div className="oh-probe-banner" data-tone={feedback.tone} role={feedback.tone === "err" ? "alert" : "status"}>
          {feedback.summary}
        </div>
      )}
      <details className="oh-details">
        <summary aria-label={`Details for ${profile.name}`}>Details</summary>
        <div className="oh-profile-copy">
          <span>{PROTOCOL_LABELS[profile.protocol]}</span>
          <code className="oh-route-code">{profile.normalized_route}</code>
          {showTests && (
            <div className="oh-action-cluster">
              {models.length > 1 && (
                <label className="oh-field-label oh-probe-model">
                  Test model
                  <NativeSelect ariaLabel={`Test model for ${profile.name}`} value={model}
                    options={models.map((value) => ({ value, label: value }))} onChange={setSelection} disabled={disabled} />
                </label>
              )}
              <StatusPill tone={verification.tone} label={verification.label} />
              <NativeButton size="sm" type="button" aria-label={`Test text for ${profile.name}`} disabled={disabled}
                onClick={() => setPending({ profile, model, kind: "text" })}>Test text</NativeButton>
              {unsupported ? <span>Tools unsupported</span> : (
                <NativeButton size="sm" type="button" aria-label={`Test coding tools for ${profile.name}`} disabled={disabled}
                  onClick={() => setPending({ profile, model, kind: "tools" })}>Test coding tools</NativeButton>
              )}
            </div>
          )}
          {showLegacy && !isEditing && (
            <div className="oh-action-cluster">
              A copy may remain in Keychain.
              <HarnessKeyAction profile={profile} action="remove_legacy" disabled={locked || anyProbing}
                onConfirm={async () => {
                  try {
                    await onReplaceSecret(profile.profile_id, { action: "remove_legacy", expected_revision: profile.revision });
                  } catch {
                    throw new ApiFailure("remove_failed", "Couldn’t confirm removal. A copy may remain in Keychain.", 503);
                  }
                }} />
            </div>
          )}
        </div>
      </details>

      {pending?.profile === profile && pending.model === model && (
        <ConfirmDialog
          title={pending.kind === "tools" ? "Verify coding tools?" : "Verify text?"}
          confirmLabel="Run verification"
          confirmDisabled={disabled}
          onClose={() => setPending(undefined)}
          onConfirm={async () => {
            setPending(undefined);
            await onProbe(profile, model, pending.kind);
          }}
        >
          {profile.name} may charge for this {pending.kind === "tools" ? "tool call" : "text request"} to{" "}
          <code className="oh-models-summary">{model}</code>.
        </ConfirmDialog>
      )}
      {isEditing ? (
        <div className="oh-inline-edit-wrap">
          <HarnessSetupForm
            localStore={localStore}
            initial={profile}
            draft={draft}
            existingProfileIds={existingProfileIds}
            saving={saving}
            isBusy={isBusy}
            offline={offline}
            onDraftChange={onDraftChange}
            onSubmit={onSaveEdit}
            onReplaceSecret={onReplaceSecret}
            onRevokeKey={onInlineRevokeKey}
            onCancel={onCancelEdit}
          />
        </div>
      ) : null}
    </article>
  );
}
