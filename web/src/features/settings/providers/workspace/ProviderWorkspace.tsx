/** Settings → Providers workspace: left provider navigation, index and selected harness. */
import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { EngineStatus } from "../../../../api/types";
import type { ProviderList } from "../../../../generated/ProviderList";
import { refreshEngineReadiness } from "../../../../product/engines/readiness";
import { useWorkspace } from "../../../../product/state/workspace";
import { NativeButton } from "../../../../ui/native";
import { ProviderIndex } from "./ProviderIndex";
import { ProviderPage } from "./ProviderPage";
import { Callout, Mark, TonePill } from "./providerReadinessUi";
import {
  PRIORITY_PROVIDERS, baseEngineFor, isCustomAdapter, type ProviderOpenOptions, type ProviderTab,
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

interface Opener { nav?: string; row?: string; label?: string }

function MissingProvider({ id, engines, catalog, headingRef, onAddProvider, onRecheckAll }: {
  id: string;
  engines: readonly EngineStatus[];
  catalog: ProviderList | null;
  headingRef: RefObject<HTMLHeadingElement | null>;
  onAddProvider(): void;
  onRecheckAll(): Promise<void>;
}) {
  const [rechecking, setRechecking] = useState(false);
  const family = PRIORITY_PROVIDERS.find((provider) => provider.id === id) ?? null;
  const entry = catalog?.providers.find((provider) => provider.id === id);
  const name = family?.name ?? entry?.name ?? (id === "__custom" ? "Custom adapter" : id);
  const kind = family?.kind ?? (id === "__custom" ? "Custom ACP" : "External");
  const cantStart = entry?.labels.includes("cant_start") ?? false;
  const status = id === "__custom" ? { tone: "muted" as const, label: "Not added" } : cantStart ? { tone: "wait" as const, label: "Can't start" } : { tone: "muted" as const, label: "Not found" };
  void engines;
  const recheck = async () => { setRechecking(true); try { await onRecheckAll(); } finally { setRechecking(false); } };
  return (
    <div className="pw-provider">
      <h2 ref={headingRef} tabIndex={-1} className="pw-title">{name}</h2>
      <div className="pw-head">
        <Mark engine={{ id: id === "__custom" ? "custom" : id, name }} />
        <p className="pw-head-sub">{[kind, "Not set up on this computer"].join(" · ")}</p>
        <span className="pw-grow" />
        <TonePill tone={status.tone} label={status.label} />
        <span className="pw-head-actions">
          <NativeButton size="sm" variant="primary" onClick={onAddProvider}>Add provider</NativeButton>
          <NativeButton size="sm" busy={rechecking} onClick={() => void recheck()}>Recheck</NativeButton>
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
            {cantStart && entry?.note ? entry.note : `Add ${name} to configure its runtime, connections, models and usage.`}
          </p>
        </Callout>
      )}
    </div>
  );
}

export function ProviderWorkspace({
  engines, catalog, store, offline, checking, onAddProvider, onRecheck, onReloadCatalog, onEditInstance, onAddAccount, note, footer,
}: ProviderWorkspaceProps) {
  const instances = store.instances as readonly ProviderInstanceRecord[];
  const [page, setPage] = useState<WsPage>({ kind: "index" });
  const [epoch, setEpoch] = useState(0);
  const [tab, setTab] = useState<ProviderTab>("Runtime");
  const [signInToken, setSignInToken] = useState(0);
  const [openDialog, setOpenDialog] = useState<"locate" | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const headingRef = useRef<HTMLHeadingElement | null>(null);
  const opener = useRef<Opener | null>(null);
  const restoreFocus = useRef(false);
  const customEngines = engines.filter((engine) => !engine.instance_of && isCustomAdapter(engine));

  useEffect(() => {
    if (page.kind !== "index") {
      headingRef.current?.focus();
      return;
    }
    if (!restoreFocus.current) return;
    restoreFocus.current = false;
    const wanted = opener.current;
    opener.current = null;
    const root = rootRef.current;
    if (!root || !wanted) return;
    const byNav = wanted.nav ? root.querySelector<HTMLElement>(`[data-pw-nav="${wanted.nav}"]`) : null;
    const byRow = !byNav && wanted.row ? root.querySelector<HTMLElement>(`[data-pw-open="${wanted.row}"]`) : null;
    const byLabel = !byNav && !byRow && wanted.label
      ? [...root.querySelectorAll<HTMLElement>("button")].find((element) => (element.getAttribute("aria-label") ?? element.textContent ?? "").trim() === wanted.label) ?? null
      : null;
    (byNav ?? byRow ?? byLabel)?.focus();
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
      setPage({ kind: "index" });
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [page]);

  const openProvider = (id: string, options: ProviderOpenOptions & { opener?: Opener | null } = {}) => {
    restoreFocus.current = false;
    setTab(options.tab ?? "Runtime");
    setSignInToken(options.signIn ? 1 : 0);
    setOpenDialog(options.dialog ?? null);
    setPage({ kind: "provider", id });
    if (options.opener !== undefined) opener.current = options.opener;
  };

  const onIndex = () => {
    restoreFocus.current = false;
    opener.current = null;
    setPage({ kind: "index" });
  };

  const navProvider = (id: string, label: string, options: ProviderOpenOptions = {}) => {
    const navHas = PRIORITY_PROVIDERS.some((provider) => provider.id === id) || customEngines.some((engine) => engine.id === id);
    openProvider(id, { ...options, opener: { nav: navHas ? id : undefined, row: id, label } });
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

  // One provider's Recheck: read engines again, then ask for a fresh readiness probe for that provider only. Every mounted
  // reader of its shared record updates; other providers are not probed and no catalog or preference is written.
  const recheckProvider = async (id: string) => {
    await useWorkspace.getState().refreshEngines();
    await refreshEngineReadiness(id);
  };

  const currentTab = (next: ProviderTab) => {
    setTab(next);
    if (next !== "Connections") setSignInToken(0);
  };

  const navCurrent = (key: string) => {
    if (page.kind === "index") return key === "all";
    return page.id === key;
  };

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
        onOpen={(id, options) => navProvider(id, id, options)}
        onAddProvider={onAddProvider}
        onRecheckAll={recheckAll}
        onRecheckProvider={recheckProvider}
        note={note}
        footer={footer}
      />
    );
  } else {
    const engine = engines.find((entry) => entry.id === page.id) ?? engines.find((entry) => entry.instance_of === page.id);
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
        headingRef={headingRef}
        onAddProvider={onAddProvider}
        onEditInstance={onEditInstance}
        onAddAccount={onAddAccount}
        onGone={onIndex}
      />
    ) : (
      <MissingProvider
        key={page.id}
        id={page.id}
        engines={engines}
        catalog={catalog}
        headingRef={headingRef}
        onAddProvider={onAddProvider}
        onRecheckAll={recheckAll}
      />
    );
  }

  return (
    <div ref={rootRef} className="provider-workspace">
      <div className="pw-layout">
        <nav className="pw-nav" aria-label="Providers">
          <button type="button" className="pw-nav-item" data-pw-nav="all" aria-current={navCurrent("all") ? "page" : undefined} onClick={onIndex}>All providers</button>
          {PRIORITY_PROVIDERS.map((provider) => {
            const label = baseEngineFor(engines, provider.id)?.name ?? provider.name;
            return (
              <button
                key={provider.id}
                type="button"
                className="pw-nav-item"
                data-pw-nav={provider.id}
                aria-current={navCurrent(provider.id) ? "page" : undefined}
                onClick={() => navProvider(provider.id, label)}
              >
                {label}
              </button>
            );
          })}
          {customEngines.length > 0 ? customEngines.map((engine) => (
            <button
              key={engine.id}
              type="button"
              className="pw-nav-item"
              data-pw-nav={engine.id}
              aria-current={navCurrent(engine.id) ? "page" : undefined}
              onClick={() => navProvider(engine.id, engine.name)}
            >
              {engine.name}
            </button>
          )) : (
            <button
              type="button"
              className="pw-nav-item"
              data-pw-nav="__custom"
              aria-current={navCurrent("__custom") ? "page" : undefined}
              onClick={() => navProvider("__custom", "Custom adapter")}
            >
              Custom adapter
            </button>
          )}
        </nav>
        <main className="pw-main">{content}</main>
      </div>
    </div>
  );
}
