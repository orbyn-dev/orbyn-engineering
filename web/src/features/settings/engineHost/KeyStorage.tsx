import { useRef, useState, type FormEvent, type ReactNode } from "react";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { NativeButton } from "../../../ui/native";
import { SettingRow } from "../rows/SettingRow";
import { SettingsBanner } from "../rows/SettingsBanner";
import { KEYCHAIN_ACCESS_DENIED, KEYCHAIN_DENIED, KEYCHAIN_LOCKED, type Chip, type KeyStorage, type StorageChoice, engineHostApi, useKeyStorage, plain } from "../../enginehost";
import { HostPill, reasonOf } from "./HostParts";
import "./engineHost.css";

/**
 * The per-engine opt-in to keep an API key in the system keychain, behind a setting. The key is typed into one password field and
 * goes outward once, as the argument of `saveKey`. It is never a field the screens read: the field is uncontrolled (React puts no
 * value attribute in the page), is emptied the moment it is read, is never kept in state, a log or a URL, and vanishes with its
 * dialog. After saving, nothing shows any part of the key. The keychain is the only place Orbyn stores one; when it refuses,
 * Orbyn stores nothing and no file is written.
 */

type Variant = "list" | "detail";
type Step = "ask" | "enter" | "replace" | "remove";

const CHIPS = new Map<string, Chip>(Object.entries({
  not_asked: { label: "Not asked", tone: "plain" },
  saved: { label: "Saved", tone: "ok" },
  declined: { label: "Declined", tone: "plain" },
  rejected: { label: "Rejected", tone: "err" },
  saving: { label: "Saving", tone: "info", spin: true },
  removing: { label: "Removing", tone: "info", spin: true },
  locked: { label: "Locked", tone: "err" },
  denied: { label: "Denied", tone: "err" },
  access_denied: { label: "Access denied", tone: "err" },
  remove_failed: { label: "Saved", tone: "ok" },
  opted_in_no_key: { label: "Opted in, no key", tone: "info" },
}));

/** A choice the service sent that this screen does not know is Unknown; it never looks like Saved. */
const chipOf = (choice: string): Chip => CHIPS.get(choice) ?? { label: "Unknown", tone: "plain" };

function line(name: string, choice: StorageChoice, variant: Variant): string {
  switch (choice) {
    case "saved": return variant === "list" ? `Saved in your keychain. It goes to ${name}.` : "Saved in your keychain";
    case "declined": return variant === "list" ? `Not saved. Orbyn stores nothing; ${name} keeps its own sign-in.` : `Orbyn stores nothing; ${name} keeps its own sign-in.`;
    case "saving": return "Saving it in your keychain…";
    case "removing": return "Removing it from the keychain…";
    case "locked":
    case "denied":
    case "access_denied": return "Not saved. Orbyn stores nothing.";
    case "rejected": return `Saved in your keychain. ${name} rejected it.`;
    case "remove_failed": return "Still saved in your keychain";
    case "opted_in_no_key": return "Opted in, no key saved. Orbyn stores nothing yet.";
    case "not_asked": return variant === "list" ? "Not asked yet. Orbyn stores nothing until you choose." : "Orbyn stores nothing until you choose.";
    default: return "";
  }
}

const bannerOf = (name: string, choice: StorageChoice): { text: string; retry: boolean; label?: string } | null => {
  switch (choice) {
    case "locked": return { text: "The keychain is locked. Unlock it, then try again.", retry: true };
    case "denied": return { text: "The system didn’t let Orbyn use the keychain. Allow it in the system’s keychain settings, then try again.", retry: true };
    case "access_denied": return { text: "macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access, then try again.", retry: true };
    case "rejected": return { text: `${name} didn’t accept the saved key. Replace it or remove it.`, retry: false };
    case "remove_failed": return { text: "Orbyn couldn’t remove the key from the keychain. Try again.", retry: true };
    case "opted_in_no_key": return { text: "The key wasn’t saved. Retype it to try again, or remove the opt-in.", retry: true, label: "Retry" };
    default: return null;
  }
};

/** The one hidden field and its two buttons. The value is read once, on Save key, and the field is emptied at that moment. */
function KeyDialog({ title, lead, label, busy, error, onCancel, onSave }: {
  title: string; lead: string; label: string; busy: boolean; error: string | null; onCancel(): void; onSave(key: string): void;
}) {
  const field = useRef<HTMLInputElement>(null);
  const [filled, setFilled] = useState(false);
  const save = () => {
    const input = field.current;
    if (!input || input.value === "" || busy) return;
    const key = input.value;
    input.value = "";
    setFilled(false);
    onSave(key);
  };
  const submit = (event: FormEvent) => { event.preventDefault(); save(); };
  return (
    <Dialog title={title} busy={busy} onClose={onCancel}
      footer={<>
        <NativeButton disabled={busy} onClick={onCancel}>Cancel</NativeButton>
        <NativeButton variant="primary" busy={busy} disabled={!filled} onClick={save}>Save key</NativeButton>
      </>}>
      <form onSubmit={submit} autoComplete="off" data-form-type="other">
        <p>{lead}</p>
        <label className="eh-key">
          <span>{label}</span>
          <input ref={field} type="password" name="orbyn-api-key" data-dialog-focus autoComplete="new-password" autoCapitalize="off" autoCorrect="off" spellCheck={false}
            data-lpignore="true" data-1p-ignore="true" data-bwignore="true" data-form-type="other" aria-describedby="eh-key-hint" disabled={busy}
            onChange={(event) => setFilled(event.target.value !== "")} />
        </label>
        <p id="eh-key-hint" className="setting-line-desc">Hidden while you type. Never written to a file or a log.</p>
        {error ? <p className="field-error" role="alert">{error}</p> : null}
      </form>
    </Dialog>
  );
}

/** Everything one engine's key row can do: the dialogs, one write per click, and the ways the keychain refuses. */
function useEntry(row: KeyStorage, replace: (next: KeyStorage) => void, onChanged?: () => void) {
  const name = plain(row.name);
  const [step, setStep] = useState<Step | null>(null);
  const [busy, setBusy] = useState<"saving" | "removing" | "declining" | null>(null);
  const [failed, setFailed] = useState<{ kind: "locked" | "denied" | "access_denied"; intent: "save" | "decline"; replacing: boolean } | "remove_failed" | "optin_remove_failed" | null>(null);
  const [error, setError] = useState<string | null>(null);
  // What the service said a removal stopped; it stays until the next click on this row.
  const [stopped, setStopped] = useState<number | null>(null);
  // A second click while the first request is in flight is not a second write.
  const pending = useRef(false);

  const guarded = async (phase: NonNullable<typeof busy>, write: () => Promise<KeyStorage>, onFail: (failure: unknown) => void) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(phase);
    setError(null);
    setStopped(null);
    try {
      const next = await write();
      setStopped(phase === "removing" && typeof next.stopped === "number" ? next.stopped : null);
      replace(next);
      setFailed(null);
      setStep(null);
      onChanged?.();
    } catch (failure) {
      onFail(failure);
    } finally {
      pending.current = false;
      setBusy(null);
    }
  };

  // A refused save can leave the opt-in on with no key; ask the service, so the row says so without a reload. A read, never a write.
  const refresh = async () => {
    try {
      const mine = (await engineHostApi().storage())?.find((entry) => entry.engine_id === row.engine_id);
      if (mine) replace(mine);
    } catch { /* the row keeps what it had */ }
  };
  const holdsKey = row.choice === "saved" || row.choice === "rejected" || row.choice === "remove_failed";
  const replacing = holdsKey;
  const keychainFailure = (intent: "save" | "decline") => (failure: unknown) => {
    const code = failure && typeof failure === "object" && "code" in failure ? (failure as { code: unknown }).code : null;
    if (code === KEYCHAIN_LOCKED || code === KEYCHAIN_DENIED || code === KEYCHAIN_ACCESS_DENIED) {
      // Nothing falls back to a file: the key is not saved, and the row says what is needed.
      const kind = code === KEYCHAIN_LOCKED ? "locked" : code === KEYCHAIN_DENIED ? "denied" : "access_denied";
      setFailed({ kind, intent, replacing: intent === "save" && holdsKey });
      setStep(null);
    } else setError(reasonOf(failure));
  };

  const save = (key: string) => guarded("saving", () => engineHostApi().saveKey(row.engine_id, key), async (failure) => {
    await refresh();
    keychainFailure("save")(failure);
  });
  const decline = () => guarded("declining", () => engineHostApi().decline(row.engine_id), keychainFailure("decline"));
  const remove = () => guarded("removing", () => engineHostApi().removeKey(row.engine_id), () => { setFailed("remove_failed"); setStep(null); });

  const removeOptIn = () => guarded("declining", () => engineHostApi().removeOptIn(row.engine_id), () => { setFailed("optin_remove_failed"); setStep(null); });
  const keychain = typeof failed === "object" && failed ? failed : null;

  const choice: StorageChoice = busy === "removing" ? "removing"
    : busy === "saving" ? "saving"
    : failed === "remove_failed" ? "remove_failed"
    : keychain && !keychain.replacing ? keychain.kind : row.choice;
  const close = () => { if (!pending.current) { setStep(null); setError(null); } };
  const retry = () => {
    // A lock the service itself reported (no click here caused it): ask the keychain again, which writes nothing and needs no key.
    if (!failed && (row.choice === "locked" || row.choice === "denied" || row.choice === "access_denied")) { void guarded("declining", () => engineHostApi().retryKeychain(row.engine_id), keychainFailure("save")); return; }
    if (failed === "remove_failed") { void remove(); return; }
    if (failed === "optin_remove_failed") { void removeOptIn(); return; }
    if (failed && failed.intent === "decline") { void decline(); return; }
    // The key was emptied when it was read, so a refused save asks for it again; no copy is kept to resend.
    setFailed(null);
    setStep(replacing ? "replace" : "enter");
  };

  const dialogs = (
    <>
      {step === "ask" ? (
        <Dialog title={`Let Orbyn keep ${name}’s API key in your keychain?`} busy={busy !== null} onClose={close}
          footer={<>
            <NativeButton data-dialog-focus disabled={busy !== null} onClick={close}>Not now</NativeButton>
            <NativeButton busy={busy === "declining"} disabled={busy !== null} onClick={() => void decline()}>Don’t store</NativeButton>
            <NativeButton variant="primary" disabled={busy !== null} onClick={() => setStep("enter")}>Continue</NativeButton>
          </>}>
          <p>Saved in your system keychain for {name} and never shown again. If declined, {name} uses its own sign-in. Removable anytime.</p>
          {error ? <p className="field-error" role="alert">{error}</p> : null}
        </Dialog>
      ) : null}
      {step === "enter" ? <KeyDialog title={`${name} API key`} lead="Paste the key. Saved in your keychain and never shown again." label="API key" busy={busy === "saving"} error={error} onCancel={close} onSave={save} /> : null}
      {step === "replace" ? <KeyDialog title={`Replace ${name}’s API key`} lead="Paste the new key. Replaces the saved key once stored." label="New API key" busy={busy === "saving"} error={error} onCancel={close} onSave={save} /> : null}
      {step === "remove" ? (
        <ConfirmDialog title={`Remove ${name}’s API key from the keychain?`} tone="danger" cancelFocus onClose={close} confirmLabel="Remove key" onConfirm={remove}>
          <p>Deletes the saved key and stops running {name} threads, including named accounts.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );

  const idle = busy === null;
  const actions = (variant: Variant): ReactNode => {
    if (!idle) return null;
    if (row.choice === "opted_in_no_key") return <NativeButton size="sm" variant="ghost" aria-label={`Remove opt-in for ${name}`} onClick={() => void removeOptIn()}>Remove opt-in</NativeButton>;
    if (choice === "saved" || choice === "rejected" || choice === "remove_failed") {
      return <>
        <NativeButton size="sm" variant="ghost" aria-label={`Replace… ${name} API key`} onClick={() => setStep("replace")}>Replace…</NativeButton>
        {variant === "detail" ? <NativeButton size="sm" variant="ghost" aria-label={`Remove… ${name} API key`} onClick={() => setStep("remove")}>Remove…</NativeButton> : null}
      </>;
    }
    if (choice === "declined") return <NativeButton size="sm" aria-label={`Use keychain… for ${name}`} onClick={() => setStep("ask")}>Use keychain…</NativeButton>;
    if (choice === "not_asked") return <NativeButton size="sm" aria-label={`Choose… key storage for ${name}`} onClick={() => setStep("ask")}>Choose…</NativeButton>;
    return null;
  };
  // A refused replace leaves the saved key where it was: the row stays Saved, the banner says so, and Remove… stays.
  const banner = failed === "optin_remove_failed" ? { text: "Orbyn couldn’t remove the opt-in. Try again.", retry: true }
    : keychain && keychain.replacing ? {
      text: keychain.kind === "access_denied"
        ? "The new key wasn’t saved; macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access, then try again."
        : "The new key wasn’t saved; the old key is still in your keychain.",
      retry: true,
    }
    : bannerOf(name, choice);
  const notice = stopped === null ? null : stopped === 0 ? "Removed. No running threads were stopped." : `Removed. Stopped: ${stopped} running ${stopped === 1 ? "thread" : "threads"}.`;
  return { name, choice, actions, dialogs, banner, notice, retry, busy: busy !== null };
}

function Banner({ name, text, onRetry, busy, label = "Try again" }: { name: string; text: string; onRetry: (() => void) | null; busy: boolean; label?: string }) {
  return <SettingsBanner tone="err" actions={onRetry ? <NativeButton size="sm" busy={busy} aria-label={`${label} for ${name}`} onClick={onRetry}>{label}</NativeButton> : undefined}>{text}</SettingsBanner>;
}

function GroupRow({ row, replace }: { row: KeyStorage; replace(next: KeyStorage): void }) {
  const entry = useEntry(row, replace);
  return (
    <>
      <div role="row" className="set-tr">
        <span role="cell"><span className="set-mark set-mark-logo" title={entry.name}><ProviderLogo provider={row.engine_id} size={16} decorative /></span></span>
        <span role="cell"><span className="name">{entry.name}</span><br /><span className="sub eh-sub">{line(entry.name, entry.choice, "list")}</span></span>
        <span role="cell" className="eh-chips"><HostPill chip={chipOf(entry.choice)} /></span>
        <span role="cell" className="row-actions">{entry.actions("list")}</span>
      </div>
      {entry.banner ? <div role="row" className="eh-row-error"><span role="cell"><Banner name={entry.name} text={entry.banner.text} onRetry={entry.banner.retry ? entry.retry : null} busy={entry.busy} label={entry.banner.label} /></span></div> : null}
      {entry.notice ? <div role="row" className="eh-row-error"><span role="cell"><p className="setting-line-desc" role="status">{entry.notice}</p></span></div> : null}
      {entry.dialogs}
    </>
  );
}

/** The API key storage group of the Providers page. Nothing is drawn until the service offers at least one engine. */
export function KeyStorageGroup() {
  const { rows, replace } = useKeyStorage();
  if (!rows || rows.length === 0) return null;
  return (
    <>
      <div className="set-grp">API key storage</div>
      <p className="setting-line-desc eh-caption">Saved per engine in your system keychain and never shown again.</p>
      <div className="set-tbl eh-table" role="table" aria-label="API key storage">
        {rows.map((row) => <GroupRow key={row.engine_id} row={row} replace={replace} />)}
      </div>
    </>
  );
}

function DetailRow({ row, replace, envVar, onChanged }: { row: KeyStorage; replace(next: KeyStorage): void; envVar?: string; onChanged?(): void }) {
  const entry = useEntry(row, replace, onChanged);
  return (
    <>
      {entry.banner ? <Banner name={entry.name} text={entry.banner.text} onRetry={entry.banner.retry ? entry.retry : null} busy={entry.busy} label={entry.banner.label} /> : null}
      <SettingRow title="API key" description={line(entry.name, entry.choice, "detail")}>
        <HostPill chip={chipOf(entry.choice)} />{entry.actions("detail")}
      </SettingRow>
      {entry.notice ? <p className="setting-line-desc" role="status">{entry.notice}</p> : null}
      <p className="setting-line-desc eh-caption">
        {envVar
          ? <>Saved in your system keychain as <code>{envVar}</code> when enabled.</>
          : "Saved per engine in your system keychain when enabled."}
      </p>
      {entry.dialogs}
    </>
  );
}

export interface KeyStorageState {
  rows: KeyStorage[] | null;
  replace(next: KeyStorage): void;
}

function ManagedKeyStorageRow({ engineId, envVar, onChanged }: { engineId: string; envVar?: string; onChanged?(): void }) {
  const { rows, replace } = useKeyStorage();
  const row = rows?.find((entry) => entry.engine_id === engineId);
  if (!rows || !row) return null;
  return <DetailRow row={row} replace={replace} envVar={envVar} onChanged={onChanged} />;
}

/** The API key row on one engine's detail page. Nothing when the service does not offer this engine. */
export function KeyStorageRow({ engineId, envVar, onChanged, storage }: {
  engineId: string;
  envVar?: string;
  onChanged?(): void;
  storage?: KeyStorageState;
}) {
  if (storage) {
    const row = storage.rows?.find((entry) => entry.engine_id === engineId);
    if (!storage.rows || !row) return null;
    return <DetailRow row={row} replace={storage.replace} envVar={envVar} onChanged={onChanged} />;
  }
  return <ManagedKeyStorageRow engineId={engineId} envVar={envVar} onChanged={onChanged} />;
}
