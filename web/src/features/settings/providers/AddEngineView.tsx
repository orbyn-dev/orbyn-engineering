import { Check, CloudOff, RefreshCw, Search } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { AcpRegistryEntry, EngineStatus } from "../../../api/types";
import type { ProviderEntry } from "../../../generated/ProviderEntry";
import type { ProviderList } from "../../../generated/ProviderList";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { Empty, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { addRegistryEntry, api, listRegistry } from "../api";
import { SettingsBanner } from "../rows/SettingsBanner";
import "../engineHost/engineHost.css";
import { hasProviderDetail } from "./providerDetailFamily";
import { LABEL_TEXT } from "./providerLabels";
import { useProviderList } from "./ProviderTable";
import { BackBar } from "./ProviderViews";

const HOW_PILL: Record<string, { pill: string; line: string }> = {
  binary: { pill: "Binary", line: "Checksummed binary" },
  npx: { pill: "npx", line: "Runs with npx · downloads when you start it" },
  uvx: { pill: "uvx", line: "Runs with uvx · downloads when you start it" },
};

const EXTRA_LABELS = new Set<ProviderEntry["labels"][number]>(["unmanaged", "not_verified", "limited_support"]);

function extraChips(entry: ProviderEntry | undefined) {
  return (entry?.labels ?? [])
    .filter((label) => EXTRA_LABELS.has(label))
    .map((label) => (
      <span key={label} className="set-pill dot">
        {LABEL_TEXT[label]}
      </span>
    ));
}

function detectedState(engine: EngineStatus, entry?: ProviderEntry): {
  pill: { tone: "ok" | "warn" | "err" | "dot"; label: string; check?: boolean };
  error: string | null;
  note: string | null;
} {
  const startFailed = engine.start_issue?.kind === "failed" || entry?.labels.includes("start_failed");
  if (startFailed) {
    return {
      pill: { tone: "err", label: "Start failed" },
      error: engine.start_issue?.message ?? entry?.note ?? "Engine failed to start.",
      note: null,
    };
  }
  if (entry?.labels.includes("cant_start")) {
    return {
      pill: { tone: "err", label: LABEL_TEXT.cant_start },
      error: entry.note ?? engine.problem ?? "Engine cannot start.",
      note: null,
    };
  }
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out" || entry?.labels.includes("signed_out")) {
    return {
      pill: { tone: "warn", label: "Needs sign-in" },
      error: null,
      note: engine.start_issue?.message ?? entry?.note ?? null,
    };
  }
  if (!engine.installed || entry?.labels.includes("not_found")) {
    return {
      pill: { tone: "dot", label: "Not found" },
      error: null,
      note: entry?.note ?? "Not found on this computer.",
    };
  }
  const foundNote = [
    engine.path ?? null,
    engine.version ?? null,
    entry?.note ?? null,
  ].filter(Boolean).join(" · ") || null;
  return {
    pill: { tone: "ok", label: "Found", check: true },
    error: null,
    note: foundNote,
  };
}

/**
 * Settings › Providers › Add engine: detected engines, ACP registry entries with inline
 * install/sign-in/error pills (no modals), and unbuilt Planned engines with no active install button.
 */
export function AddEngineView({
  onBack,
  onOpen,
  catalogOverride,
}: {
  onBack(): void;
  onOpen(id: string): void;
  /** Test seam for passing a pre-built catalog when needed. */
  catalogOverride?: ProviderList | null;
}) {
  const [query, setQuery] = useState("");
  const [installingIds, setInstallingIds] = useState<ReadonlySet<string>>(() => new Set());
  const installingRef = useRef(new Set<string>());
  const [installErrors, setInstallErrors] = useState<Record<string, string>>({});
  const [recheckError, setRecheckError] = useState<string | null>(null);
  const [rechecking, setRechecking] = useState(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const offline = useConnection((state) => state.offline);
  const enginesData = useWorkspace((state) => state.engines.data) ?? [];
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const baseEngines = enginesData.filter((engine) => !engine.instance_of);
  const { catalog: fetchedCatalog, reload: reloadCatalog } = useProviderList(enginesData);
  const catalog = catalogOverride !== undefined ? catalogOverride : fetchedCatalog;

  const registry = useAsync("add-engine-registry", (signal) => listRegistry("", signal), { keep: true });

  const needle = query.trim().toLowerCase();
  const matchesNeedle = (text: string) => needle === "" || text.toLowerCase().includes(needle);

  const catalogById = new Map<string, ProviderEntry>();
  for (const entry of catalog?.providers ?? []) {
    catalogById.set(entry.id, entry);
  }

  const detectedEngines = baseEngines.filter((engine) => {
    const entry = catalogById.get(engine.id);
    return matchesNeedle(`${engine.name} ${engine.id} ${entry?.note ?? ""} ${engine.path ?? ""}`);
  });

  const extraCatalogRows = (catalog?.providers ?? []).filter(
    (entry) =>
      !entry.registered
      && entry.group !== "planned"
      && !entry.labels.includes("planned")
      && !baseEngines.some((engine) => engine.id === entry.id)
      && matchesNeedle(`${entry.name} ${entry.id} ${entry.note ?? ""}`),
  );

  const registryEntries = (registry.data ?? []).filter((entry) =>
    matchesNeedle(`${entry.name} ${entry.id} ${entry.description}`),
  );

  const plannedEntries = (catalog?.providers ?? []).filter(
    (entry) =>
      (entry.group === "planned" || (!entry.registered && entry.labels.includes("planned")))
      && matchesNeedle(`${entry.name} ${entry.id} ${entry.note ?? ""}`),
  );

  const recheck = async () => {
    setRechecking(true);
    setRecheckError(null);
    try {
      await api.refreshEngines();
      await refreshEngines();
      if (!mounted.current) return;
      await reloadCatalog();
      if (!mounted.current) return;
      registry.reload();
    } catch (failure) {
      if (mounted.current) setRecheckError(toFailure(failure).message);
    } finally {
      if (mounted.current) setRechecking(false);
    }
  };

  const install = async (entry: AcpRegistryEntry) => {
    if (installingRef.current.has(entry.id) || installingRef.current.size > 0) return;
    installingRef.current.add(entry.id);
    setInstallingIds(new Set(installingRef.current));
    setInstallErrors((prev) => {
      if (!(entry.id in prev)) return prev;
      const next = { ...prev };
      delete next[entry.id];
      return next;
    });
    try {
      await addRegistryEntry(entry.id, entry.installable[0]);
      await refreshEngines();
      if (!mounted.current) return;
      await reloadCatalog();
      if (!mounted.current) return;
      registry.reload();
    } catch (failure) {
      if (!mounted.current) return;
      const message = toFailure(failure).message;
      setInstallErrors((prev) => ({ ...prev, [entry.id]: message }));
    } finally {
      installingRef.current.delete(entry.id);
      if (mounted.current) setInstallingIds(new Set(installingRef.current));
    }
  };

  const hasAny =
    detectedEngines.length > 0
    || extraCatalogRows.length > 0
    || registryEntries.length > 0
    || plannedEntries.length > 0;

  return (
    <>
      <BackBar title="Add engine" onBack={onBack}>
        <Button
          small
          icon={<RefreshCw size={13} aria-hidden />}
          busy={rechecking || (registry.refreshing && registry.status === "ready")}
          onClick={() => void recheck()}
        >
          Check again
        </Button>
      </BackBar>

      <label className="set-find">
        <Search size={13} aria-hidden />
        <input
          aria-label="Search engines"
          placeholder="Search engines"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
      </label>

      {offline ? (
        <SettingsBanner icon={<CloudOff size={16} aria-hidden />}>
          You’re offline. Detected engines and install states reflect the last check.
        </SettingsBanner>
      ) : null}

      {recheckError ? (
        <SettingsBanner tone="err">{recheckError}</SettingsBanner>
      ) : null}

      {registry.status === "error" && !registry.data && !offline ? (
        <SettingsBanner
          tone="err"
          actions={<Button small icon={<RefreshCw size={13} aria-hidden />} onClick={registry.reload}>Retry</Button>}
        >
          Couldn’t load the ACP registry. {registry.error.message}
        </SettingsBanner>
      ) : null}

      {registry.status === "loading" && !hasAny ? (
        <Loading label="Loading engines" rows={4} />
      ) : !hasAny ? (
        needle ? (
          <Empty title={`No engine matches “${query.trim()}”`}>
            <p>Check the spelling or clear the search.</p>
          </Empty>
        ) : (
          <Empty title="No engines available" />
        )
      ) : (
        <div className="set-tbl eh-table" role="table" aria-label="Add engine">
          {detectedEngines.length > 0 || extraCatalogRows.length > 0 ? (
            <div role="rowgroup" aria-label="Detected engines">
              <div role="row" className="set-grp-row">
                <span role="rowheader" className="set-grp">Detected engines</span>
              </div>
              {detectedEngines.map((engine) => {
                const entry = catalogById.get(engine.id);
                const state = detectedState(engine, entry);
                const openable = hasProviderDetail(engine) && (entry?.openable ?? true);
                return (
                  <div key={engine.id} role="row" className="set-tr">
                    <span role="cell">
                      <span
                        className="set-mark"
                        style={engine.accent ? { background: engine.accent, color: "#fff" } : undefined}
                      >
                        {engine.name.charAt(0).toUpperCase()}
                      </span>
                    </span>
                    <span role="cell">
                      <span className="name">{engine.name}</span>
                      {state.error ? (
                        <>
                          <br />
                          <span className="sub field-error" role="alert">{state.error}</span>
                        </>
                      ) : state.note ? (
                        <>
                          <br />
                          <span className="sub">{state.note}</span>
                        </>
                      ) : null}
                      {engine.sign_in_command && state.pill.label === "Needs sign-in" ? (
                        <>
                          <br />
                          <span className="mono t3">{engine.sign_in_command}</span>
                        </>
                      ) : null}
                    </span>
                    <span role="cell" className="eh-chips">
                      <span className={`set-pill ${state.pill.tone}`}>
                        {state.pill.check ? <Check size={13} aria-hidden /> : null}
                        {state.pill.label}
                      </span>
                      {extraChips(entry)}
                    </span>
                    <span role="cell" className="row-actions">
                      {openable ? (
                        <Button small onClick={() => onOpen(engine.id)}>Open</Button>
                      ) : null}
                    </span>
                  </div>
                );
              })}
              {extraCatalogRows.map((entry) => {
                const isCantStart = entry.labels.includes("cant_start");
                return (
                  <div key={entry.id} role="row" className="set-tr">
                    <span role="cell">
                      <span className="set-mark">{entry.name.charAt(0).toUpperCase()}</span>
                    </span>
                    <span role="cell">
                      <span className="name">{entry.name}</span>
                      {entry.note ? (
                        <>
                          <br />
                          <span className={isCantStart ? "sub field-error" : "sub"} role={isCantStart ? "alert" : undefined}>
                            {entry.note}
                          </span>
                        </>
                      ) : null}
                    </span>
                    <span role="cell" className="eh-chips">
                      <span className={isCantStart ? "set-pill err" : "set-pill dot"}>
                        {isCantStart ? LABEL_TEXT.cant_start : LABEL_TEXT.not_found}
                      </span>
                    </span>
                    <span role="cell" className="row-actions" />
                  </div>
                );
              })}
            </div>
          ) : null}

          {registryEntries.length > 0 ? (
            <div role="rowgroup" aria-label="ACP registry">
              <div role="row" className="set-grp-row">
                <span role="rowheader" className="set-grp">ACP registry</span>
              </div>
              {registryEntries.map((entry) => {
                const linked = entry.engine ? enginesData.find((engine) => engine.id === entry.engine) : undefined;
                const how = HOW_PILL[entry.installable[0] ?? ""];
                const busy = installingIds.has(entry.id);
                const installLocked = installingIds.size > 0;
                const installError = installErrors[entry.id];
                const linkedState = linked ? detectedState(linked, catalogById.get(linked.id)) : null;

                return (
                  <div key={entry.id} role="row" className="set-tr">
                    <span role="cell">
                      <span className="set-mark">{entry.name.charAt(0).toUpperCase()}</span>
                    </span>
                    <span role="cell">
                      <span className="name">{entry.name}</span>
                      {installError ? (
                        <>
                          <br />
                          <span className="sub field-error" role="alert">{installError}</span>
                        </>
                      ) : linkedState?.error ? (
                        <>
                          <br />
                          <span className="sub field-error" role="alert">{linkedState.error}</span>
                        </>
                      ) : (
                        <>
                          <br />
                          <span className="sub">
                            {linked
                              ? `Found${linked.version ? ` · ${linked.version}` : ""}`
                              : entry.engine
                                ? "Found"
                                : how
                                  ? how.line
                                  : entry.description}
                          </span>
                        </>
                      )}
                      {linked?.sign_in_command && linkedState?.pill.label === "Needs sign-in" ? (
                        <>
                          <br />
                          <span className="mono t3">{linked.sign_in_command}</span>
                        </>
                      ) : null}
                    </span>
                    <span role="cell" className="eh-chips">
                      {installError ? (
                        <span className="set-pill err">Error</span>
                      ) : linkedState ? (
                        <span className={`set-pill ${linkedState.pill.tone}`}>
                          {linkedState.pill.check ? <Check size={13} aria-hidden /> : null}
                          {linkedState.pill.label}
                        </span>
                      ) : entry.engine ? (
                        <span className="set-pill ok">
                          <Check size={13} aria-hidden />
                          Found
                        </span>
                      ) : (
                        <>
                          <span className="set-pill dot">Not found</span>
                          {how ? <span className="set-pill">{how.pill}</span> : <span className="set-pill">Not available</span>}
                        </>
                      )}
                    </span>
                    <span role="cell" className="row-actions">
                      {!entry.engine && entry.installable.length > 0 ? (
                        <Button
                          small
                          aria-label={`Install ${entry.name}`}
                          busy={busy}
                          disabled={installLocked || offline}
                          onClick={() => void install(entry)}
                        >
                          {busy ? "Installing…" : "Install"}
                        </Button>
                      ) : !entry.engine ? (
                        <span className="t3">Can’t be installed here</span>
                      ) : linked && hasProviderDetail(linked) ? (
                        <Button small onClick={() => onOpen(linked.id)}>Open</Button>
                      ) : null}
                    </span>
                  </div>
                );
              })}
            </div>
          ) : null}

          {plannedEntries.length > 0 ? (
            <div role="rowgroup" aria-label="Not built yet">
              <div role="row" className="set-grp-row">
                <span role="rowheader" className="set-grp">Not built yet</span>
              </div>
              {plannedEntries.map((entry) => (
                <div key={entry.id} role="row" className="set-tr">
                  <span role="cell">
                    <span className="set-mark">{entry.name.charAt(0).toUpperCase()}</span>
                  </span>
                  <span role="cell">
                    <span className="name">{entry.name}</span>
                    {entry.note ? (
                      <>
                        <br />
                        <span className="sub">{entry.note}</span>
                      </>
                    ) : null}
                  </span>
                  <span role="cell" className="eh-chips">
                    <span className="set-pill planned">Planned</span>
                  </span>
                  <span role="cell" className="row-actions" />
                </div>
              ))}
            </div>
          ) : null}
        </div>
      )}
    </>
  );
}
