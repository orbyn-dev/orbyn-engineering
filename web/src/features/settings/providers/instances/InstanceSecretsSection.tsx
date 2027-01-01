import { KeyRound, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, ApiFailure } from "../../api";
import { toFailure } from "../../../../lib/useAsync";
import { NativeButton } from "../../../../ui/native";
import { validEnvKey } from "../providerInstanceData";

type PendingConfirmation =
  | { kind: "remove"; key: string; instanceId: string }
  | { kind: "overwrite"; key: string; instanceId: string; unverifiedKeys: boolean };

type PendingFocusTarget =
  | { kind: "cancel" }
  | { kind: "removeTrigger"; key: string }
  | { kind: "addTrigger" }
  | { kind: "keyInput" }
  | { kind: "valueInput" }
  | { kind: "afterRemove"; removedIndex: number };

function focusReturnTargetFor(confirm: PendingConfirmation): PendingFocusTarget {
  return confirm.kind === "remove" ? { kind: "removeTrigger", key: confirm.key } : { kind: "addTrigger" };
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary);
}

function secretForms(secret: string): string[] {
  const out = new Set<string>([secret, encodeURIComponent(secret), JSON.stringify(secret).slice(1, -1)]);
  const addB64 = (b64: string) => { out.add(b64); out.add(b64.replace(/=+$/, "")); };
  try { addB64(btoa(secret)); } catch { /* non-Latin-1 */ }
  try { addB64(encodeBase64(new TextEncoder().encode(secret))); } catch { /* unavailable */ }
  return [...out].filter((form) => form !== "").sort((a, b) => b.length - a.length);
}

function scrubSecret(text: string, secret?: string): string {
  if (!secret) return text;
  let clean = text;
  for (const form of secretForms(secret)) clean = clean.split(form).join("[removed]");
  return clean;
}

function formatInstanceSecretError(failure: unknown, secret?: string): string {
  if (failure instanceof ApiFailure) {
    if (failure.code === "keychain_access_denied") {
      return "macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access.";
    }
    if (failure.code === "keychain_blocked") {
      return "The OS keychain is locked or refused access. Unlock it, then try again.";
    }
    const clean = scrubSecret(failure.message, secret).trim();
    if (failure.code === "keychain_unavailable") return clean || "There is no usable keychain on this computer.";
    if (failure.code === "keychain_failed") return clean || "The keychain could not be used. Try again.";
    return clean || "Something went wrong.";
  }
  return scrubSecret(toFailure(failure).message, secret);
}

/**
 * Write-only OS keychain secrets for a saved provider instance.
 * Only key names are listed or rendered; secret values are never displayed or retained after save.
 */
export function InstanceSecretsSection({
  instanceId,
  isCreate,
  disabled,
}: {
  instanceId: string;
  isCreate: boolean;
  disabled?: boolean;
}) {
  const [available, setAvailable] = useState(true);
  const [keys, setKeys] = useState<string[]>([]);
  const [keysLoaded, setKeysLoaded] = useState(false);
  const [loading, setLoading] = useState(!isCreate);
  const [busy, setBusy] = useState(false);
  const [secretKey, setSecretKey] = useState("");
  const [secretValue, setSecretValue] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [pendingConfirm, setPendingConfirm] = useState<PendingConfirmation | null>(null);

  const sectionRef = useRef<HTMLElement>(null);
  const keyInputRef = useRef<HTMLInputElement>(null);
  const valueInputRef = useRef<HTMLInputElement>(null);
  const addButtonRef = useRef<HTMLButtonElement>(null);
  const cancelButtonRef = useRef<HTMLButtonElement>(null);
  const removeTriggerRefs = useRef(new Map<string, HTMLButtonElement>());
  const pendingFocusRef = useRef<PendingFocusTarget | null>(null);
  const inFlightRef = useRef(false);
  const epochRef = useRef(0);

  useEffect(() => {
    const epoch = ++epochRef.current;
    inFlightRef.current = false;
    setBusy(false); setAvailable(true); setKeys([]); setKeysLoaded(false);
    setSecretKey(""); setSecretValue(""); setPendingConfirm(null); setError(null);
    pendingFocusRef.current = null;
    if (isCreate || !instanceId) { setLoading(false); return () => { epochRef.current += 1; }; }
    const controller = new AbortController();
    setLoading(true);
    api.instanceSecretKeys(instanceId, controller.signal).then(
      (status) => {
        if (controller.signal.aborted || epochRef.current !== epoch) return;
        setAvailable(status.available); setKeys(status.keys); setKeysLoaded(true); setLoading(false);
      },
      (failure: unknown) => {
        if (controller.signal.aborted || epochRef.current !== epoch) return;
        setError(formatInstanceSecretError(failure)); setLoading(false);
      },
    );
    return () => { epochRef.current += 1; controller.abort(); };
  }, [instanceId, isCreate]);

  useLayoutEffect(() => {
    const target = pendingFocusRef.current;
    if (!target || busy) return;
    if (target.kind === "cancel") {
      if (!pendingConfirm) return;
      pendingFocusRef.current = null;
      if (cancelButtonRef.current && !cancelButtonRef.current.disabled) cancelButtonRef.current.focus();
      return;
    }
    if (pendingConfirm || loading || !available) return;
    pendingFocusRef.current = null;
    const focusIfReady = (element: HTMLElement | null | undefined) => {
      if (element && !element.hasAttribute("disabled")) element.focus();
      else if (keyInputRef.current && !keyInputRef.current.disabled) keyInputRef.current.focus();
    };
    if (target.kind === "removeTrigger") focusIfReady(removeTriggerRefs.current.get(target.key));
    else if (target.kind === "addTrigger") focusIfReady(addButtonRef.current);
    else if (target.kind === "keyInput") focusIfReady(keyInputRef.current);
    else if (target.kind === "valueInput") focusIfReady(valueInputRef.current);
    else {
      const nextKey = keys.length > 0 ? keys[Math.min(target.removedIndex, keys.length - 1)] : undefined;
      focusIfReady(nextKey ? removeTriggerRefs.current.get(nextKey) : undefined);
    }
  }, [pendingConfirm, keys, available, loading, busy]);

  useEffect(() => {
    if (!pendingConfirm) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      const openDialogs = document.querySelectorAll("dialog[open]");
      const topDialog = openDialogs.length > 0 ? openDialogs[openDialogs.length - 1] : null;
      if (topDialog && sectionRef.current && !topDialog.contains(sectionRef.current)) return;
      event.preventDefault();
      event.stopPropagation();
      if (busy) return;
      pendingFocusRef.current = focusReturnTargetFor(pendingConfirm);
      setPendingConfirm(null);
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [pendingConfirm, busy]);

  const trimmedKey = secretKey.trim();
  const keyInvalid = trimmedKey !== "" && !validEnvKey(trimmedKey);
  const normalizedKey = trimmedKey.toUpperCase();
  const matchedExistingKey =
    trimmedKey !== "" && !keyInvalid
      ? (keys.find((existing) => existing.trim().toUpperCase() === normalizedKey) ?? null)
      : null;
  const canSave = !disabled && !busy && available && trimmedKey !== "" && !keyInvalid && secretValue !== "";

  const handleCancelConfirm = () => {
    if (inFlightRef.current || busy || !pendingConfirm) return;
    pendingFocusRef.current = focusReturnTargetFor(pendingConfirm);
    setPendingConfirm(null);
  };

  const performSave = async (keyToSave: string) => {
    if (inFlightRef.current || disabled || busy || !available || keyToSave === "" || !validEnvKey(keyToSave) || secretValue === "") return;
    if (pendingConfirm?.kind === "overwrite" && pendingConfirm.instanceId !== instanceId) return;
    const epoch = epochRef.current;
    const targetInstanceId = instanceId;
    const valueToSave = secretValue;
    inFlightRef.current = true;
    setBusy(true);
    setError(null);
    setSecretValue("");
    try {
      const next = await api.saveInstanceSecret(targetInstanceId, keyToSave, valueToSave);
      if (epochRef.current !== epoch) return;
      setAvailable(next.available);
      setKeys(next.keys);
      setKeysLoaded(true);
      setSecretKey("");
      if (pendingConfirm?.kind === "overwrite") pendingFocusRef.current = { kind: "keyInput" };
      setPendingConfirm(null);
    } catch (failure) {
      if (epochRef.current !== epoch) return;
      pendingFocusRef.current = { kind: "valueInput" };
      setPendingConfirm(null);
      setError(formatInstanceSecretError(failure, valueToSave));
    } finally {
      if (epochRef.current === epoch) { inFlightRef.current = false; setBusy(false); }
    }
  };

  const handleAddClick = () => {
    if (!canSave || inFlightRef.current) return;
    if (matchedExistingKey !== null || !keysLoaded) {
      setError(null);
      pendingFocusRef.current = { kind: "cancel" };
      setPendingConfirm({ kind: "overwrite", key: trimmedKey, instanceId, unverifiedKeys: !keysLoaded });
      return;
    }
    setPendingConfirm(null);
    void performSave(trimmedKey);
  };

  const openRemoveConfirm = (key: string) => {
    if (inFlightRef.current || disabled || busy) return;
    setError(null);
    pendingFocusRef.current = { kind: "cancel" };
    setPendingConfirm({ kind: "remove", key, instanceId });
  };

  const handleConfirmRemove = async (confirm: Extract<PendingConfirmation, { kind: "remove" }>) => {
    if (inFlightRef.current || disabled || busy || confirm.instanceId !== instanceId) return;
    const epoch = epochRef.current;
    const removedIndex = keys.indexOf(confirm.key);
    inFlightRef.current = true;
    setBusy(true);
    setError(null);
    try {
      const next = await api.removeInstanceSecret(confirm.instanceId, confirm.key);
      if (epochRef.current !== epoch) return;
      setAvailable(next.available);
      setKeys(next.keys);
      setKeysLoaded(true);
      pendingFocusRef.current = { kind: "afterRemove", removedIndex: removedIndex >= 0 ? removedIndex : 0 };
      setPendingConfirm(null);
    } catch (failure) {
      if (epochRef.current !== epoch) return;
      pendingFocusRef.current = { kind: "cancel" };
      setError(formatInstanceSecretError(failure));
    } finally {
      if (epochRef.current === epoch) { inFlightRef.current = false; setBusy(false); }
    }
  };

  return (
    <section ref={sectionRef} className="inst-section" aria-label="Secret keys">
      <div className="inst-section-head">
        <div>
          <span className="inst-section-title">Secret keys</span>
          <small className="inst-section-hint">Stored write-only in your OS keychain. Values are never shown again.</small>
        </div>
      </div>
      {isCreate ? (
        <small className="inst-section-hint">Save this instance first to store secret keys in your OS keychain.</small>
      ) : loading ? (
        <small className="inst-section-hint">Checking keychain…</small>
      ) : !available ? (
        <small className="inst-section-hint">OS keychain is not available on this computer.</small>
      ) : (
        <>
          {keys.length > 0 ? (
            <div className="inst-secret-chips" role="list" aria-label="Stored secret keys">
              {keys.map((key) => {
                const isRemovingThis = pendingConfirm?.kind === "remove" && pendingConfirm.key === key;
                return (
                  <span key={key} className={isRemovingThis ? "inst-secret-chip is-pending" : "inst-secret-chip"} role="listitem">
                    <KeyRound size={12} aria-hidden />
                    <code>{key}</code>
                    <button
                      ref={(el) => { if (el) removeTriggerRefs.current.set(key, el); else removeTriggerRefs.current.delete(key); }}
                      type="button"
                      className="inst-chip-remove"
                      aria-label={`Remove secret ${key}`}
                      aria-expanded={isRemovingThis}
                      disabled={disabled || busy}
                      onClick={() => openRemoveConfirm(key)}
                    >
                      <X size={12} aria-hidden />
                    </button>
                  </span>
                );
              })}
            </div>
          ) : null}
          <div className="inst-secret-add">
            <input
              ref={keyInputRef}
              className="mono"
              placeholder="OPENAI_API_KEY"
              aria-label="Secret key name"
              aria-invalid={keyInvalid ? true : undefined}
              value={secretKey}
              spellCheck={false}
              disabled={disabled || busy}
              onChange={(e) => { setSecretKey(e.target.value); setError(null); if (pendingConfirm?.kind === "overwrite") setPendingConfirm(null); }}
            />
            <input
              ref={valueInputRef}
              type="password"
              placeholder="Secret value"
              aria-label="Secret value"
              autoComplete="new-password"
              value={secretValue}
              disabled={disabled || busy}
              onChange={(e) => { setSecretValue(e.target.value); setError(null); if (pendingConfirm?.kind === "overwrite") setPendingConfirm(null); }}
            />
            <NativeButton ref={addButtonRef} size="sm" disabled={!canSave} busy={busy} onClick={handleAddClick}>Add secret</NativeButton>
          </div>
          {!keyInvalid && matchedExistingKey !== null && pendingConfirm?.kind !== "overwrite" ? (
            <small className="inst-section-hint">
              <code>{trimmedKey}</code> already has a saved secret on <code>{instanceId}</code>. Saving will ask to replace it.
            </small>
          ) : null}
          {pendingConfirm ? (
            <div
              className="inst-secret-confirm"
              role="group"
              aria-label={pendingConfirm.kind === "remove" ? `Confirm removing secret ${pendingConfirm.key}` : `Confirm replacing secret ${pendingConfirm.key}`}
            >
              {pendingConfirm.kind === "remove" ? (
                <p>Remove write-only secret <code>{pendingConfirm.key}</code> from <code>{pendingConfirm.instanceId}</code>? Its value is stored only in your OS keychain and cannot be recovered after removal.</p>
              ) : pendingConfirm.unverifiedKeys ? (
                <p>Stored secret keys for <code>{pendingConfirm.instanceId}</code> could not be verified. Saving <code>{pendingConfirm.key}</code> may overwrite an existing write-only keychain value that cannot be read back.</p>
              ) : (
                <p>Replace existing write-only secret <code>{pendingConfirm.key}</code> on <code>{pendingConfirm.instanceId}</code>? The previous keychain value cannot be read back and will be overwritten.</p>
              )}
              <div className="inst-secret-confirm-actions">
                <NativeButton ref={cancelButtonRef} size="sm" variant="secondary" disabled={busy} onClick={handleCancelConfirm}>Cancel</NativeButton>
                {pendingConfirm.kind === "remove" ? (
                  <NativeButton size="sm" variant="danger" busy={busy} disabled={disabled} onClick={() => void handleConfirmRemove(pendingConfirm)}>Remove secret</NativeButton>
                ) : (
                  <NativeButton size="sm" variant="danger" busy={busy} disabled={disabled || !canSave} onClick={() => void performSave(pendingConfirm.key)}>Replace secret</NativeButton>
                )}
              </div>
            </div>
          ) : null}
          {keyInvalid ? (
            <small className="inst-err" role="alert">Use letters, digits, and underscores (starting with a letter or _).</small>
          ) : null}
          {error ? <small className="inst-err" role="alert">{error}</small> : null}
        </>
      )}
    </section>
  );
}
