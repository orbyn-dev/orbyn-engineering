import { useLayoutEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../../../ui/Dialog";
import { KeyRound, Pencil, ShieldAlert, Trash2, Wrench, Zap } from "lucide-react";
import type { ManagedProviderProfile, UpsertProfileSpec } from "../../../api/endpoints/harness";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { NativeButton, NativeSelect, StatusPill } from "../../../ui/native";
import { HarnessSetupForm } from "./HarnessSetupForm";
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
  detail?: string;
}

export interface HarnessProfileCardProps {
  profile: ManagedProviderProfile;
  existingProfileIds: readonly string[];
  isEditing: boolean;
  isProbing: boolean;
  anyProbing: boolean;
  isBusy: boolean;
  saving: boolean;
  offline: boolean;
  feedback?: ProbeFeedback & { profile: ManagedProviderProfile; model: string };
  cardError?: string | null;
  onStartEdit(): void;
  onCancelEdit(): void;
  onSaveEdit(spec: UpsertProfileSpec): Promise<void>;
  onReplaceSecret(profileId: string, apiKey: string): Promise<void>;
  onProbe(profile: ManagedProviderProfile, model: string, kind: ProbeKind): Promise<void>;
  onStopProbe(): void;
  onRevokeKey(profile: ManagedProviderProfile): Promise<void>;
  onInlineRevokeKey(profile: ManagedProviderProfile): Promise<void>;
  onRequestDelete(profile: ManagedProviderProfile): void;
}

function keyBadge(profile: ManagedProviderProfile): { label: string; kind: "ok" | "warn" | "err" | "muted" } {
  if (profile.auth_mode === "none_local_trusted") {
    return { label: "Local · no key", kind: "muted" };
  }
  if (profile.credential_revoked) {
    return { label: "Revoked", kind: "err" };
  }
  if (profile.has_credential === true) {
    return { label: "Key saved", kind: "ok" };
  }
  return { label: "No key", kind: "warn" };
}

export function HarnessProfileCard({
  profile,
  existingProfileIds,
  isEditing,
  isProbing,
  anyProbing,
  isBusy,
  saving,
  offline,
  feedback,
  cardError,
  onStartEdit,
  onCancelEdit,
  onSaveEdit,
  onReplaceSecret,
  onProbe,
  onStopProbe,
  onRevokeKey,
  onInlineRevokeKey,
  onRequestDelete,
}: HarnessProfileCardProps) {
  const brand = resolveHarnessProfileBrand(profile);
  const keyState = keyBadge(profile);
  const models = getProfileModels(profile);
  const usable = isProfileUsable(profile);
  const [selection, setSelection] = useState(profile.model_id);
  const [pending, setPending] = useState<{ profile: ManagedProviderProfile; model: string; kind: "tools" | "text" }>();
  const editButtonRef = useRef<HTMLButtonElement | null>(null);
  const wasEditingRef = useRef(isEditing);
  useLayoutEffect(() => {
    const wasEditing = wasEditingRef.current;
    wasEditingRef.current = isEditing;
    if (!wasEditing || isEditing) return;
    const active = document.activeElement;
    const droppedToBody = !active || active === document.body || active === document.documentElement;
    if (droppedToBody && editButtonRef.current?.isConnected && !editButtonRef.current.disabled) {
      editButtonRef.current.focus();
    }
  }, [isEditing]);
  const model = models.includes(selection) ? selection : profile.model_id;
  const { verification, tools, unsupported } = modelProof(profile, model);
  const needsUpgrade = typeof profile.probe_generation !== "string";
  const disabled = needsUpgrade || offline || isBusy || anyProbing || isEditing || !usable || saving;
  const canRevoke = profile.auth_mode !== "none_local_trusted" && profile.has_credential === true && !profile.credential_revoked;

  return (
    <article className="oh-card oh-profile-card" aria-label={`API provider ${profile.name}`}>
      <div className="oh-profile-head">
        <div className="oh-profile-id">
          <span className="oh-logo-tile" aria-hidden="true">
            <ProviderLogo provider={brand} size={20} decorative />
          </span>
          <div className="oh-profile-copy">
            <div className="oh-profile-title-row">
              <h3 className="oh-profile-name">{profile.name}</h3>
              <span className="oh-chip">{PROTOCOL_LABELS[profile.protocol]}</span>
              <span className="oh-key-chip" data-kind={keyState.kind}>
                <KeyRound size={11} aria-hidden />
                {keyState.label}
              </span>
            </div>
            <div className="oh-profile-meta">
              <code className="oh-mono oh-route-code">{profile.normalized_route}</code>
              <span className="oh-meta-sep" aria-hidden="true">·</span>
              <span className="oh-models-summary">
                {models.length} {models.length === 1 ? "model" : "models"} · Default:{" "}
                <code className="oh-mono">{profile.model_id}</code>
              </span>
            </div>
          </div>
        </div>
      </div>
      <div className="oh-action-cluster">
        {models.length > 1 && (
          <label className="oh-field-label oh-probe-model">
            Test model
            <NativeSelect
              ariaLabel="Test model"
              value={model}
              options={models.map((value) => ({ value, label: value }))}
              onChange={setSelection}
              disabled={disabled}
            />
          </label>
        )}
        <StatusPill tone={verification.tone} label={verification.label} />
      </div>

      {needsUpgrade ? (
        <p className="oh-field-hint" role="note">Update the Orbyn service to test individual models.</p>
      ) : !tools ? (
        <p className="oh-tools-callout" data-tone={profile.credential_revoked ? "err" : "warn"} role="note">
          {profile.credential_revoked || profile.verification === "restricted" ? (
            <>
              <ShieldAlert size={14} aria-hidden />
              <span>API key revoked. Save a new key and verify coding tools to resume runs on this provider.</span>
            </>
          ) : !usable ? (
            <>
              <KeyRound size={14} aria-hidden />
              <span>No API key saved yet. Edit this provider to save a key in your OS Keychain.</span>
            </>
          ) : (
            <>
              <Wrench size={14} aria-hidden />
              <span>
                {unsupported ? "Coding tools are unavailable for this model." : "Verify this model before using coding tools."}
              </span>
            </>
          )}
        </p>
      ) : null}

      {cardError ? <p className="field-error" role="alert">{cardError}</p> : null}

      {feedback?.profile === profile && feedback.model === model ? (
        <div className="oh-probe-banner" data-tone={feedback.tone} role={feedback.tone === "err" ? "alert" : "status"}>
          <span>{feedback.summary}</span>
          {feedback.detail ? <code className="oh-mono">{feedback.detail}</code> : null}
        </div>
      ) : null}

      <div className="oh-profile-actions">
        <div className="oh-action-cluster">
          {isProbing ? (
            <NativeButton size="sm" type="button" aria-label={`Stop probe for ${profile.name}`} onClick={onStopProbe}>
              Stop probe
            </NativeButton>
          ) : (
            <>
              <NativeButton
                size="sm"
                type="button"
                aria-label={`Test connection for ${profile.name}`}
                disabled={disabled}
                icon={<Zap size={13} aria-hidden />}
                onClick={() => void onProbe(profile, model, "connection")}
              >
                Test connection
              </NativeButton>
              <NativeButton
                size="sm"
                type="button"
                aria-label={`Verify text for ${profile.name}`}
                disabled={disabled}
                onClick={() => setPending({ profile, model, kind: "text" })}
              >
                Verify text
              </NativeButton>
              <NativeButton
                size="sm"
                variant={usable && !tools ? "primary" : "secondary"}
                type="button"
                aria-label={`Verify coding tools for ${profile.name}`}
                disabled={disabled || unsupported}
                icon={<Wrench size={13} aria-hidden />}
                onClick={() => setPending({ profile, model, kind: "tools" })}
              >
                Verify coding tools
              </NativeButton>
            </>
          )}
        </div>

        <div className="oh-action-cluster">
          <NativeButton
            ref={editButtonRef}
            size="sm"
            variant="ghost"
            type="button"
            aria-label={isEditing ? `Close edit for ${profile.name}` : `Edit ${profile.name}`}
            disabled={offline || isBusy || isProbing}
            aria-expanded={isEditing}
            icon={<Pencil size={13} aria-hidden />}
            onClick={() => (isEditing ? onCancelEdit() : onStartEdit())}
          >
            {isEditing ? "Close edit" : "Edit"}
          </NativeButton>
          {canRevoke ? (
            <NativeButton
              size="sm"
              variant="ghost"
              type="button"
              aria-label={`Revoke key for ${profile.name}`}
              disabled={offline || isBusy || isProbing}
              onClick={() => void onRevokeKey(profile)}
            >
              Revoke key
            </NativeButton>
          ) : null}
          <NativeButton
            size="sm"
            variant="danger"
            type="button"
            aria-label={`Delete ${profile.name}`}
            disabled={offline || isBusy || isProbing}
            icon={<Trash2 size={13} aria-hidden />}
            onClick={() => onRequestDelete(profile)}
          >
            Delete
          </NativeButton>
        </div>
      </div>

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
            key={`${profile.profile_id}:${profile.revision}:${profile.has_credential ? "k" : "n"}:${profile.credential_revoked ? "r" : "a"}`}
            initial={profile}
            existingProfileIds={existingProfileIds}
            saving={saving}
            isBusy={isBusy}
            offline={offline}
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
