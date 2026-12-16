/** Settings → Providers workspace: left provider navigation, index, selected harness and the shared readiness pages (frames providers-index, provider-*, provider-readiness-states, provider-readiness-shared). */
import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { EngineStatus } from "../../../../api/types";
import type { ProviderList } from "../../../../generated/ProviderList";
import { refreshEngineReadiness } from "../../../../product/engines/readiness";
import { useWorkspace } from "../../../../product/state/workspace";
import { NativeButton } from "../../../../ui/native";
import { ProviderIndex } from "./ProviderIndex";
import { ProviderPage } from "./ProviderPage";
import { Callout, Facts, Mark, SummaryStrip, TonePill } from "./providerReadinessUi";
import {
  PRIORITY_PROVIDERS, STEP_LABELS, baseEngineFor, displayedActions, formatProbeTime, isCustomAdapter, readinessStagePlan,
  readinessStatus, shortenHome, stageOf, useEngineCapabilities, useReadiness, type ProviderOpenOptions, type ProviderTab, type ReadinessRecord,
} from "./providerWorkspaceData";
import type { ProviderInstanceRecord } from "../providerInstanceData";
import type { InstanceStore } from "../ProviderInstances";
import "./providerWorkspace.css";
import "./providerAreas.css";

export interface ProviderWorkspaceProps {
  engines: readonly EngineStatus[];
  catalog: ProviderList | null;
  store: InstanceStore;
  offline: boolean;
  checking: boolean;
  onAddProvider(): void;
  onReloadCatalog(): Promise<void>;
  onEditInstance(id: string): void;
  onAddAccount(driver: string): void;
  note?: ReactNode;
  footer?: ReactNode;
}

type WsPage =
  | { kind: "index" }
  | { kind: "provider"; id: string }
  | { kind: "states" }
  | { kind: "shared"; id?: string };

interface Opener { nav?: string; row?: string; label?: string }

const READINESS_STATES: { title: string; tone?: "warn" | "alert" | "ok"; status: string; body: string; step: string; action: string }[] = [
  { title: "Ready", status: "Ready", body: "All five steps passed. Last probe 11:58. Role capabilities are listed separately; a role is offered only what Orbyn confirmed for this runtime, version and host.", step: "First failing step: none.", action: "Recheck" },
  { title: "Stale or offline", tone: "warn", status: "Offline · last known", body: "Showing the result from 11:58. Values may have changed. Keep the last known state and timestamp; do not replace them with zeros or a generic warning.", step: "First failing step: unknown while offline.", action: "Recheck" },
  { title: "Expired session", tone: "alert", status: "Sign in", body: "Session expired at 10:42. Sign in again, then Recheck. Later steps stay Not checked. A reinstall is not offered for an authentication failure.", step: "First failing step: Authenticated.", action: "Sign in · Recheck" },
  { title: "No models", tone: "warn", status: "No models", body: "Signed in, but the provider returned no model list. If it declares a working default, show the default as unverified rather than an empty list. A missing model list is different from a provider with no usable model.", step: "First failing step: Model available.", action: "Refresh models · Recheck" },
  { title: "Incompatible executable", tone: "alert", status: "Incompatible", body: "An installed version older than the supported range is explained with alternatives; Orbyn never silently switches paths. Locate executable is offered for external providers only; a bundled runtime offers Repair Orbyn.", step: "First failing step: Installed.", action: "Locate executable · Recheck" },
  { title: "Checking · one probe", status: "Checking", body: "One probe is in flight. The last result and timestamp stay visible; no zeros are inferred. Settings, Crew setup and the chat picker share the probe, and late responses for a previous account are discarded.", step: "First failing step: pending.", action: "Recheck (disabled while checking)" },
  { title: "Chat works, role limited", tone: "warn", status: "Role limited", body: "A working chat model can still be unsuitable for a role. Capabilities are labelled individually: follow-up, steer, stop, resume and skills. A role is offered only the verified capabilities.", step: "First failing step: none; one role capability is unavailable.", action: "Open role capabilities" },
];

function ReadinessStatesPage({ headingRef, onOpenProvider, onOpenShared, onIndex }: {
  headingRef: RefObject<HTMLHeadingElement | null>;
  onOpenProvider(id: string): void;
  onOpenShared(id?: string): void;
  onIndex(): void;
}) {
  return (
    <div className="pw-reference">
      <h2 ref={headingRef} tabIndex={-1} className="pw-title">Provider readiness states</h2>
      <p className="pw-subtitle">
        Show the first failing step, keep later steps Not checked, and offer only the action that fixes the failure. Stale and offline
        views keep the last known result and timestamp. One in-flight probe is shared across views; never send paid model traffic
        during discovery.
      </p>
      <p className="pw-muted">
        Reference copy for every provider. The recovery action appears on the provider’s own page at its first failing step; these
        cards change nothing.
      </p>
      {READINESS_STATES.map((state) => (
        <Callout key={state.title} title={state.title} tone={state.tone}>
          <p>{state.body}</p>
          <p className="pw-state-step">{state.step}</p>
          <p className="pw-state-action">Recovery action: {state.action}</p>
        </Callout>
      ))}
      <Callout
        title="Recovery actions are offered at the failing step"
        actions={<>
          <NativeButton size="sm" variant="primary" onClick={onIndex}>Open providers</NativeButton>
          <NativeButton size="sm" onClick={() => onOpenProvider("deepseek")}>DeepSeek repair</NativeButton>
          <NativeButton size="sm" onClick={() => onOpenProvider("antigravity")}>Antigravity failure</NativeButton>
          <NativeButton size="sm" onClick={() => onOpenShared()}>Shared record</NativeButton>
        </>}
      >
        <p>
          Locate executable only for external providers. DeepSeek Harness offers Repair Orbyn and no path picker. Sign in, Refresh
          models and Recheck appear where they fix the failure. Background discovery never sends paid model traffic.
        </p>
      </Callout>
    </div>
  );
}

const ROLE_LABELS: [string, keyof ReadinessRecord["role_capabilities"]][] = [
  ["Follow-up", "follow_up"], ["Steer", "steer"], ["Stop", "stop"], ["Resume", "resume"], ["Skills", "skills"],
];

function SharedRecordPage({ engines, sharedId, headingRef, onOpenProvider, onOpenStates }: {
  engines: readonly EngineStatus[];
  sharedId?: string;
  headingRef: RefObject<HTMLHeadingElement | null>;
  onOpenProvider(id: string, options?: { tab?: ProviderTab; signIn?: boolean }): void;
  onOpenStates(): void;
}) {
  let candidate: EngineStatus | null = null;
  if (sharedId) candidate = engines.find((engine) => engine.id === sharedId) ?? null;
  if (!candidate) candidate = engines.find((engine) => engine.installed && !engine.instance_of && (engine.auth === "logged_out" || engine.start_issue || engine.problem)) ?? null;
  if (!candidate) candidate = PRIORITY_PROVIDERS.map((provider) => baseEngineFor(engines, provider.id)).find((engine): engine is EngineStatus => engine !== null) ?? null;
  if (!candidate) candidate = engines.find((engine) => !engine.instance_of) ?? null;
  const { record, checking, refresh } = useReadiness(candidate);
  const [rechecking, setRechecking] = useState(false);
  const recheck = async () => {
    if (!candidate) return;
    setRechecking(true);
    try { await useWorkspace.getState().refreshEngines(); refresh(); } finally { setRechecking(false); }
  };
  const limited = candidate ? isCustomAdapter(candidate) : false;
  const status = candidate
    ? readinessStatus(record, { limited, loading: checking && !record, engine: candidate })
    : { label: "No providers", tone: "muted" as const };
  const acts = candidate && record ? displayedActions(record, candidate, limited) : [];
  const first = record?.first_failing_step;
  const failed = record && first ? stageOf(record, first) : null;
  const sentence = (() => {
    if (!candidate || !record) return "";
    const parts: string[] = [];
    if (record.runtime.path) parts.push(`Executable ${shortenHome(record.runtime.path)}.`);
    if (first) {
      const detail = (failed?.detail ?? (failed?.status === "unknown" ? "not verified" : "not ready")).replace(/\.+$/, "");
      parts.push(`${STEP_LABELS[first]}: ${detail}.`);
      const later = readinessStagePlan(record).filter((stage) => stage.status === "not_checked").length;
      if (later > 0) parts.push(`${later} later step${later === 1 ? "" : "s"} not checked.`);
    } else {
      parts.push("All five readiness steps passed.");
    }
    return parts.join(" ");
  })();
  const caps = record?.role_capabilities;
  const roleLine = caps ? ROLE_LABELS.map(([label, key]) => `${label} ${caps[key] ? "available" : "unavailable"}`).join(" · ") : "Not read";
  return (
    <div className="pw-reference">
      <h2 ref={headingRef} tabIndex={-1} className="pw-title">One readiness record</h2>
      <p className="pw-subtitle">
        Settings, Crew setup and the chat picker read one readiness record for the same executable, profile, account and host. The
        failure, timestamp, role capability and next action stay identical; no view shows an older or friendlier result.
      </p>
      {!candidate ? (
        <Callout title="No provider registered yet"><p>Register a provider to see its shared readiness record here.</p></Callout>
      ) : (
        <>
          <section className="pw-shared-card" aria-label={`Settings → Providers: ${candidate.name}`}>
            <div className="pw-account-head">
              <h3>Settings → Providers</h3>
              <TonePill tone="muted" label={candidate.name} />
              <span className="pw-grow" />
              <TonePill tone={status.tone} label={status.label} />
            </div>
            <SummaryStrip>
              <span>First failing step <b>{first ? `${STEP_LABELS[first]}${failed?.status === "unknown" ? " (not verified)" : ""}` : "none"}</b></span>
              <span>Last probe <b>{record ? formatProbeTime(record.probed_at) : "—"}</b></span>
              <span>Record key <b>{record?.key ?? "—"}</b></span>
            </SummaryStrip>
            <p>{sentence}</p>
            <div className="pw-controls">
              {acts.includes("sign_in") ? (
                <NativeButton size="sm" variant="primary" onClick={() => onOpenProvider(candidate.id, { tab: "Connections", signIn: true })}>Sign in</NativeButton>
              ) : null}
              <NativeButton size="sm" variant={acts.includes("sign_in") ? "secondary" : "primary"} onClick={() => onOpenProvider(candidate.id, { tab: "Runtime" })}>
                Open {candidate.name}
              </NativeButton>
              <NativeButton size="sm" busy={rechecking || checking} onClick={() => void recheck()}>Recheck</NativeButton>
            </div>
          </section>
          <div className="pw-pending-grid">
            <section className="pw-shared-card" aria-label="Crew setup readiness">
              <div className="pw-account-head">
                <h3>Reviewer · Crew setup</h3>
                <TonePill tone="good" label="Same record" />
              </div>
              <p>
                {candidate
                  ? <>Crew setup reads this same record through the shared readiness hook. A role assigned to {candidate.name} shows {status.label}{first ? ` at ${STEP_LABELS[first]}` : ""} with the action above; the unsent draft is kept and roles on other providers continue.</>
                  : "No provider is registered yet."}
              </p>
            </section>
            <section className="pw-shared-card" aria-label="Chat model picker readiness">
              <div className="pw-account-head">
                <h3>New chat · model picker</h3>
                <TonePill tone="good" label="Same record" />
              </div>
              <p>
                {candidate
                  ? <>The chat picker reads this same record: {candidate.name} is listed as {status.label}{first ? ` (${STEP_LABELS[first]})` : ""} with the same action. Orbyn never reroutes to another provider silently.</>
                  : "No provider is registered yet."}
              </p>
            </section>
          </div>
          <h3 className="pw-h">The record</h3>
          <Facts items={[
            ["Runtime source", record ? `${record.runtime.source}${record.runtime.version ? ` · ${record.runtime.version}` : ""}` : "Not read"],
            ["Execution host", record ? (record.host === "local" ? "Local service · this Mac" : record.host) : "—"],
            ["Profile", record?.profile ?? "Default"],
            ["Evidence", record ? `${record.evidence} · generation ${record.generation}` : "—"],
            ["First failing step", first ? STEP_LABELS[first] : record ? "none" : "—"],
            ["Role capabilities", roleLine],
          ]} />
        </>
      )}
      <Callout
        title="One record, one probe"
        actions={<>
          <NativeButton size="sm" onClick={onOpenStates}>Readiness states</NativeButton>
          <NativeButton size="sm" onClick={() => onOpenProvider(candidate?.id ?? "codex", { tab: "Runtime" })}>Open provider</NativeButton>
        </>}
      >
        <p>
          The record carries runtime source, version, execution host, last probe, first failing step and role capabilities. One
          in-flight probe is shared across views; late responses for a previous account are discarded after an account change.
          Installed alone never reads Ready. Settings, this page, Crew setup and the chat picker read the same endpoint and cache.
        </p>
      </Callout>
      <p className="pw-muted">
        <button type="button" className="pw-link-button" onClick={onOpenStates}>Readiness states</button>
      </p>
    </div>
  );
}

function MissingProvider({ id, engines, catalog, headingRef, onAddProvider, onRecheckAll, onOpenStates }: {
  id: string;
  engines: readonly EngineStatus[];
  catalog: ProviderList | null;
  headingRef: RefObject<HTMLHeadingElement | null>;
  onAddProvider(): void;
  onRecheckAll(): Promise<void>;
  onOpenStates(): void;
}) {
  const [rechecking, setRechecking] = useState(false);
  const family = PRIORITY_PROVIDERS.find((provider) => provider.id === id) ?? null;
  const entry = catalog?.providers.find((provider) => provider.id === id);
  const name = family?.name ?? entry?.name ?? (id === "__custom" ? "Custom adapter" : id);
  const kind = family?.kind ?? (id === "__custom" ? "Custom ACP" : "External");
  const { entry: matrixRow } = useEngineCapabilities(family?.id ?? (id === "__custom" ? null : id));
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
          <p>
            A custom adapter is an external ACP command that Orbyn has not verified. Add one to see the truthful limited UI: declared
            capabilities only, no undeclared controls, no cost or usage claims. Readiness reads the runtime, reachability, sign-in,
            model list and session start separately; nothing is claimed before a runtime answers.
          </p>
        </Callout>
      ) : (
        <Callout
          title={`${name} isn’t set up on this computer`}
          tone={cantStart ? "warn" : undefined}
          actions={<>
            <NativeButton size="sm" variant="primary" onClick={onAddProvider}>Add provider</NativeButton>
            <NativeButton size="sm" onClick={onOpenStates}>Readiness states</NativeButton>
          </>}
        >
          <p>
            {cantStart && entry?.note ? entry.note : `Orbyn has no registered runtime for ${name} yet. Add it to configure its runtime, connections, models, behavior and usage. Nothing is claimed until a runtime answers.`}
          </p>
        </Callout>
      )}
      <h3 className="pw-h">What Orbyn declares for this engine</h3>
      <Facts items={[
        ["Reasoning control", matrixRow ? (matrixRow.reasoning.kind === "none" ? "None declared" : `${matrixRow.reasoning.label || "Reasoning"} · ${matrixRow.reasoning.kind}${(matrixRow.reasoning.values?.length ?? 0) > 0 ? ` · ${matrixRow.reasoning.values!.map((value) => value.label).join(", ")}` : ""}`) : "Not read yet"],
        ["Readback", matrixRow ? matrixRow.readback : "Not read yet"],
        ["Billing mode", matrixRow ? matrixRow.billing : "Not read yet"],
        ["Tested version", matrixRow?.tested_version ?? "None recorded"],
        ["Evidence", "No runtime registered on this computer"],
      ]} />
      <Callout title="Installed is not usable">
        <p>
          Readiness separates installed, reachable, authenticated, model available and able to start a session. With no runtime
          registered, all five steps stay unknown; the row in the provider index shows the first failing step as soon as a runtime
          answers.
        </p>
      </Callout>
    </div>
  );
}

export function ProviderWorkspace({
  engines, catalog, store, offline, checking, onAddProvider, onReloadCatalog, onEditInstance, onAddAccount, note, footer,
}: ProviderWorkspaceProps) {
  const instances = store.instances as readonly ProviderInstanceRecord[];
  const [page, setPage] = useState<WsPage>({ kind: "index" });
  const [epoch, setEpoch] = useState(0);
  const [tab, setTab] = useState<ProviderTab>("Runtime");
  const [signInToken, setSignInToken] = useState(0);
  const [openDialog, setOpenDialog] = useState<"locate" | "repair" | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const headingRef = useRef<HTMLHeadingElement | null>(null);
  const opener = useRef<Opener | null>(null);
  const previous = useRef<WsPage | null>(null);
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
      if (previous.current) {
        const back = previous.current;
        previous.current = null;
        setPage(back);
      } else {
        restoreFocus.current = true;
        setPage({ kind: "index" });
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [page]);

  const openProvider = (id: string, options: ProviderOpenOptions & { opener?: Opener | null } = {}) => {
    previous.current = null;
    restoreFocus.current = false;
    setTab(options.tab ?? "Runtime");
    setSignInToken(options.signIn ? 1 : 0);
    setOpenDialog(options.dialog ?? null);
    setPage({ kind: "provider", id });
    if (options.opener !== undefined) opener.current = options.opener;
  };

  const openReference = (kind: "states" | "shared", id?: string) => {
    if (page.kind === "provider") previous.current = page;
    else previous.current = null;
    opener.current = { nav: kind };
    setPage(kind === "states" ? { kind: "states" } : { kind: "shared", ...(id === undefined ? {} : { id }) });
  };

  const onIndex = () => {
    previous.current = null;
    restoreFocus.current = false;
    opener.current = null;
    setPage({ kind: "index" });
  };

  const navProvider = (id: string, label: string, options: ProviderOpenOptions = {}) => {
    const navHas = PRIORITY_PROVIDERS.some((provider) => provider.id === id) || customEngines.some((engine) => engine.id === id);
    openProvider(id, { ...options, opener: { nav: navHas ? id : undefined, row: id, label } });
  };

  const recheckAll = async () => {
    await useWorkspace.getState().refreshEngines();
    setEpoch((value) => value + 1);
    await onReloadCatalog();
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
    if (page.kind === "provider") return page.id === key;
    return page.kind === key;
  };

  let content: ReactNode;
  if (page.kind === "index") {
    content = (
      <ProviderIndex
        engines={engines}
        catalog={catalog}
        instances={instances}
        offline={offline}
        checking={checking}
        epoch={epoch}
        onOpen={(id, options) => navProvider(id, id, options)}
        onAddProvider={onAddProvider}
        onRecheckAll={recheckAll}
        onRecheckProvider={recheckProvider}
        onOpenStates={() => openReference("states")}
        onOpenShared={() => openReference("shared")}
        note={note}
        footer={footer}
      />
    );
  } else if (page.kind === "states") {
    content = (
      <ReadinessStatesPage
        headingRef={headingRef}
        onOpenProvider={(id) => navProvider(id, id)}
        onOpenShared={(id) => openReference("shared", id)}
        onIndex={onIndex}
      />
    );
  } else if (page.kind === "shared") {
    content = (
      <SharedRecordPage
        key={page.id ?? "default"}
        engines={engines}
        {...(page.id === undefined ? {} : { sharedId: page.id })}
        headingRef={headingRef}
        onOpenProvider={(id, options) => openProvider(id, options ?? {})}
        onOpenStates={() => openReference("states")}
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
        onOpenStates={() => openReference("states")}
        onOpenShared={(id) => openReference("shared", id)}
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
        onOpenStates={() => openReference("states")}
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
          <div className="pw-nav-sep" role="separator" />
          <button type="button" className="pw-nav-item pw-nav-ref" data-pw-nav="states" aria-current={navCurrent("states") ? "page" : undefined} onClick={() => openReference("states")}>Readiness states</button>
          <button type="button" className="pw-nav-item pw-nav-ref" data-pw-nav="shared" aria-current={navCurrent("shared") ? "page" : undefined} onClick={() => openReference("shared")}>Shared readiness record</button>
        </nav>
        <main className="pw-main">{content}</main>
      </div>
    </div>
  );
}
