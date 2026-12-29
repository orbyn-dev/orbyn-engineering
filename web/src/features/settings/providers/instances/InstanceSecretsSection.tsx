import { KeyRound, X } from "lucide-react";
import { useEffect, useState } from "react";
import { api, ApiFailure } from "../../api";
import { toFailure } from "../../../../lib/useAsync";
import { NativeButton } from "../../../../ui/native";
import { validEnvKey } from "../providerInstanceData";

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
  const [loading, setLoading] = useState(!isCreate);
  const [busy, setBusy] = useState(false);
  const [secretKey, setSecretKey] = useState("");
  const [secretValue, setSecretValue] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (isCreate || !instanceId) {
      setLoading(false);
      return;
    }
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    api.instanceSecretKeys(instanceId, controller.signal).then(
      (status) => {
        if (controller.signal.aborted) return;
        setAvailable(status.available);
        setKeys(status.keys);
        setLoading(false);
      },
      (failure: unknown) => {
        if (controller.signal.aborted) return;
        setError(formatInstanceSecretError(failure));
        setLoading(false);
      },
    );
    return () => controller.abort();
  }, [instanceId, isCreate]);

  const trimmedKey = secretKey.trim();
  const keyInvalid = trimmedKey !== "" && !validEnvKey(trimmedKey);
  const canSave = !disabled && !busy && available && trimmedKey !== "" && !keyInvalid && secretValue !== "";

  const handleSave = async () => {
    if (!canSave) return;
    setBusy(true);
    setError(null);
    const keyToSave = trimmedKey;
    const valueToSave = secretValue;
    setSecretValue("");
    try {
      const next = await api.saveInstanceSecret(instanceId, keyToSave, valueToSave);
      setAvailable(next.available);
      setKeys(next.keys);
      setSecretKey("");
    } catch (failure) {
      setError(formatInstanceSecretError(failure, valueToSave));
    } finally {
      setBusy(false);
    }
  };

  const handleRemove = async (key: string) => {
    if (disabled || busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await api.removeInstanceSecret(instanceId, key);
      setAvailable(next.available);
      setKeys(next.keys);
    } catch (failure) {
      setError(formatInstanceSecretError(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="inst-section" aria-label="Secret keys">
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
              {keys.map((key) => (
                <span key={key} className="inst-secret-chip" role="listitem">
                  <KeyRound size={12} aria-hidden />
                  <code>{key}</code>
                  <button
                    type="button"
                    className="inst-chip-remove"
                    aria-label={`Remove secret ${key}`}
                    disabled={disabled || busy}
                    onClick={() => void handleRemove(key)}
                  >
                    <X size={12} aria-hidden />
                  </button>
                </span>
              ))}
            </div>
          ) : null}
          <div className="inst-secret-add">
            <input
              className="mono"
              placeholder="OPENAI_API_KEY"
              aria-label="Secret key name"
              aria-invalid={keyInvalid ? true : undefined}
              value={secretKey}
              spellCheck={false}
              disabled={disabled || busy}
              onChange={(event) => {
                setSecretKey(event.target.value);
                setError(null);
              }}
            />
            <input
              type="password"
              placeholder="Secret value"
              aria-label="Secret value"
              autoComplete="new-password"
              value={secretValue}
              disabled={disabled || busy}
              onChange={(event) => {
                setSecretValue(event.target.value);
                setError(null);
              }}
            />
            <NativeButton
              size="sm"
              disabled={!canSave}
              busy={busy}
              onClick={() => void handleSave()}
            >
              Add secret
            </NativeButton>
          </div>
          {keyInvalid ? (
            <small className="inst-err" role="alert">Use letters, digits, and underscores (starting with a letter or _).</small>
          ) : null}
          {error ? <small className="inst-err" role="alert">{error}</small> : null}
        </>
      )}
    </section>
  );
}
