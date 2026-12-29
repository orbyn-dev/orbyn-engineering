/** Settings → Providers workspace: single-column master list and full-width selected provider detail view. */
import { ArrowLeft } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { EngineStatus } from "../../../../api/types";
import type { ProviderList } from "../../../../generated/ProviderList";
import { useWorkspace } from "../../../../product/state/workspace";
import { NativeButton } from "../../../../ui/native";
import { ProviderIndex } from "./ProviderIndex";
import { ProviderPage } from "./ProviderPage";
import { Callout, Mark, TonePill } from "./providerReadinessUi";
import {
  PRIORITY_PROVIDERS, type ProviderOpenOptions, type ProviderTab,
} from "./providerWorkspaceData";
import type { ProviderInstanceRecord } from "../providerInstanceData";
import type { InstanceStore } from "../ProviderInstances";
import "./providerWorkspace.css";
import "../../styles/providerIndexNarrow.css";
import "./providerAreas.css";

export interface ProviderWorkspaceProps {
  engines: readonly EngineStatus[];
  catalog: ProviderList | null;
  store: InstanceStore;
  offline: boolean;
  checking: boolean;
  /** Optional controlled selected provider ID synced with URL navigation by ProvidersSection. */
  selectedProviderId?: string | null;
  onProviderChange?(id: string | null): void;
  onAddProvider(): void;
  onRecheck?(): Promise<void>;
  onReloadCatalog(): Promise<void>;
  onEditInstance(id: string): void;
  onAddAccount(driver: string): void;
  note?: ReactNode;
  footer?: ReactNode;
}

type WsPage =
  | { kind: "index" }
  | { kind: "provider"; id: string };

interface Opener { row?: string; label?: string }

function MissingProvider({ id, catalog, headingRef, onBack, onAddProvider, onRecheckAll, onRecheckStart }: {
  id: string; catalog: ProviderList | null; headingRef: RefObject<HTMLHeadingElement | null>;
  onBack(): void; onAddProvider(): void; onRecheckAll(): Promise<void>; onRecheckStart(hadFocus: boolean): void;
}) {
  const [rechecking, setRechecking] = useState(false);
  const recheckBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreRef = useRef(false);
  const prevBusyRef = useRef(false);
  useEffect(() => {
    const done = prevBusyRef.current && !rechecking;
    prevBusyRef.current = rechecking;
    if (!done || !restoreRef.current) return;
    restoreRef.current = false;
    onRecheckStart(false);
    const btn = recheckBtnRef.current, active = document.activeElement;
    if ((!active || active === document.body || active === document.documentElement || active === btn) && btn?.isConnected && !btn.disabled) btn.focus();
  }, [rechecking, onRecheckStart]);
  const family = PRIORITY_PROVIDERS.find((provider) => provider.id === id) ?? null;
  const entry = catalog?.providers.find((provider) => provider.id === id);
  const name = family?.name ?? entry?.name ?? (id === "__custom" ? "Custom adapter" : id);
  const kind = family?.kind ?? (id === "__custom" ? "Custom ACP" : "External");
  const cantStart = entry?.labels.includes("cant_start") ?? false;
  const status = id === "__custom" ? { tone: "muted" as const, label: "Not added" } : cantStart ? { tone: "wait" as const, label: "Can't start" } : { tone: "muted" as const, label: "Not found" };
  const recheck = async () => {
    const hadFocus = document.activeElement === recheckBtnRef.current;
    restoreRef.current = hadFocus; onRecheckStart(hadFocus);
    setRechecking(true); try { await onRecheckAll(); } finally { setRechecking(false); }
  };
  return (
    <div className="pw-provider">
      <div className="pw-back-bar">
        <button type="button" className="pw-back-btn" onClick={onBack}>
          <ArrowLeft size={14} strokeWidth={1.75} aria-hidden />
          <span>All providers</span>
        </button>
      </div>
      <h2 ref={headingRef} tabIndex={-1} className="pw-title">{name}</h2>
      <div className="pw-head">
        <Mark engine={{ id: id === "__custom" ? "custom" : id, name }} />
        <p className="pw-head-sub">{[kind, "Not set up on this computer"].join(" · ")}</p>
        <span className="pw-grow" />
        <TonePill tone={status.tone} label={status.label} />
        <span className="pw-head-actions">
          <NativeButton size="sm" variant="primary" onClick={onAddProvider}>Add provider</NativeButton>
          <NativeButton ref={recheckBtnRef} size="sm" busy={rechecking} onClick={() => void recheck()}>Recheck</NativeButton>
        </span>
      </div>
      {id === "__custom" ? (
        <Callout title="No custom adapter added yet" actions={<NativeButton size="sm" variant="primary" onClick={onAddProvider}>Add custom adapter</NativeButton>}>
          <p>Add an external ACP command to connect a custom provider.</p>
        </Callout>
      ) : (
        <Callout
          title={`${name} isn’t set up on this computer`}
          tone={cantStart ? "warn" : undefined}
          actions={<NativeButton size="sm" variant="primary" onClick={onAddProvider}>Add provider</NativeButton>}
        >
          <p>
            {cantStart && entry?.note ? entry.note : `Add ${name} to configure its connection, models and advanced settings.`}
          </p>
        </Callout>
      )}
    </div>
  );
}

export function ProviderWorkspace({
  engines, catalog, store, offline, checking, selectedProviderId, onProviderChange, onAddProvider, onRecheck, onReloadCatalog, onEditInstance, onAddAccount, note, footer,
}: ProviderWorkspaceProps) {
  const instances = store.instances as readonly ProviderInstanceRecord[];
  const [page, setPage] = useState<WsPage>(() => (selectedProviderId ? { kind: "provider", id: selectedProviderId } : { kind: "index" }));
  const [epoch, setEpoch] = useState(0);
  const [tab, setTab] = useState<ProviderTab>("Account & Connection");
  const [signInToken, setSignInToken] = useState(0);
  const [openDialog, setOpenDialog] = useState<"locate" | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const headingRef = useRef<HTMLHeadingElement | null>(null);
  const opener = useRef<Opener | null>(null);
  const restoreFocus = useRef(false);
  const skipHeadingFocus = useRef(false);
  const lastSyncedProvider = useRef<string | null | undefined>(selectedProviderId);

  // Sync external navigation (sidebar reset, URL hash changes, or Add provider -> Open).
  useEffect(() => {
    if (selectedProviderId === undefined) return;
    if (selectedProviderId === lastSyncedProvider.current) return;
    lastSyncedProvider.current = selectedProviderId;
    if (selectedProviderId === null) {
      setPage((current) => (current.kind === "index" ? current : { kind: "index" }));
      return;
    }
    setTab("Account & Connection");
    setSignInToken(0);
    setOpenDialog(null);
    setPage((current) => (current.kind === "provider" && current.id === selectedProviderId ? current : { kind: "provider", id: selectedProviderId }));
  }, [selectedProviderId]);

  useEffect(() => {
    if (page.kind !== "index") {
      if (skipHeadingFocus.current) {
        skipHeadingFocus.current = false;
        return;
      }
      headingRef.current?.focus();
      return;
    }
    if (!restoreFocus.current) return;
    restoreFocus.current = false;
    const wanted = opener.current;
    opener.current = null;
    const root = rootRef.current;
    if (!root || !wanted) return;
    const byRow = wanted.row ? root.querySelector<HTMLElement>(`[data-pw-open="${wanted.row}"]`) : null;
    const byLabel = !byRow && wanted.label
      ? [...root.querySelectorAll<HTMLElement>("button")].find((element) => (element.getAttribute("aria-label") ?? element.textContent ?? "").trim() === wanted.label) ?? null
      : null;
    (byRow ?? byLabel)?.focus();
  }, [page]);

  useEffect(() => {
    if (page.kind === "index") return;
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.defaultPrevented || event.key !== "Escape") return;
      if (document.querySelector('dialog[open], [role="dialog"], .shell[data-drawer="open"]')) return;
      const target = event.target;
      if (target instanceof Element && target.closest('dialog[open], [role="dialog"], [role="menu"], [role="listbox"], [role="combobox"], [contenteditable="true"], input, textarea, select')) return;
      event.preventDefault();
      restoreFocus.current = true;
      lastSyncedProvider.current = null;
      setPage({ kind: "index" });
      onProviderChange?.(null);
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [page, onProviderChange]);

  const openProvider = (id: string, options: ProviderOpenOptions & { opener?: Opener | null } = {}) => {
    restoreFocus.current = false;
    skipHeadingFocus.current = Boolean(options.signIn || options.dialog);
    lastSyncedProvider.current = id;
    setTab(options.tab ?? "Account & Connection");
    setSignInToken(options.signIn ? 1 : 0);
    setOpenDialog(options.dialog ?? null);
    setPage({ kind: "provider", id });
    if (options.opener !== undefined) opener.current = options.opener;
    onProviderChange?.(id);
  };

  const goBack = () => {
    restoreFocus.current = true;
    lastSyncedProvider.current = null;
    setPage({ kind: "index" });
    onProviderChange?.(null);
  };

  const onGone = () => {
    restoreFocus.current = false;
    opener.current = null;
    lastSyncedProvider.current = null;
    setPage({ kind: "index" });
    onProviderChange?.(null);
  };

  const recheckAll = async () => {
    if (onRecheck) {
      await onRecheck();
    } else {
      await useWorkspace.getState().refreshEngines();
      await onReloadCatalog();
    }
    setEpoch((value) => value + 1);
  };

  const currentTab = (next: ProviderTab) => {
    setTab(next);
    if (next !== "Account & Connection") setSignInToken(0);
  };

  const selectedId = page.kind === "provider" ? page.id : null;
  const selectedEngine = selectedId ? (engines.find((entry) => entry.id === selectedId) ?? engines.find((entry) => entry.instance_of === selectedId) ?? null) : null;
  const missingRecheckFocusRef = useRef(false);
  const prevMissingId = useRef<string | null>(selectedId && !selectedEngine ? selectedId : null);
  useEffect(() => {
    const restore = selectedId !== null && prevMissingId.current === selectedId && selectedEngine !== null && missingRecheckFocusRef.current;
    prevMissingId.current = selectedId && !selectedEngine ? selectedId : null;
    if (selectedId === null || selectedEngine !== null) missingRecheckFocusRef.current = false;
    const active = document.activeElement;
    if (restore && (!active || active === document.body || active === document.documentElement)) headingRef.current?.focus();
  }, [selectedId, selectedEngine]);

  let content: ReactNode;
  if (page.kind === "index") {
    content = (
      <ProviderIndex
        engines={engines}
        catalog={catalog}
        store={store}
        onEditInstance={onEditInstance}
        offline={offline}
        checking={checking}
        epoch={epoch}
        onOpen={(id, options) => openProvider(id, { ...options, opener: { row: id, label: id } })}
        onAddProvider={onAddProvider}
        onRecheckAll={recheckAll}
        note={note}
        footer={footer}
      />
    );
  } else {
    const engine = selectedEngine;
    content = engine ? (
      <ProviderPage
        key={engine.id}
        engines={engines}
        engine={engine}
        instances={instances}
        store={store}
        offline={offline}
        tab={tab}
        signInToken={signInToken}
        initialDialog={openDialog}
        onTab={currentTab}
        onBack={goBack}
        headingRef={headingRef}
        onAddProvider={onAddProvider}
        onEditInstance={onEditInstance}
        onAddAccount={onAddAccount}
        onGone={onGone}
      />
    ) : (
      <MissingProvider
        key={page.id}
        id={page.id}
        catalog={catalog}
        headingRef={headingRef}
        onBack={goBack}
        onAddProvider={onAddProvider}
        onRecheckAll={recheckAll}
        onRecheckStart={(hadFocus) => { missingRecheckFocusRef.current = hadFocus; }}
      />
    );
  }

  return (
    <div ref={rootRef} className="provider-workspace">
      <div className="pw-main">{content}</div>
    </div>
  );
}
