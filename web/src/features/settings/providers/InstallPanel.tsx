import { Check, Info, TriangleAlert } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { addRegistryEntry, api, engineInstalls } from "../api";
import type { EngineStatus } from "../../../api/types";
import type { InstallOutcome } from "../../../generated/InstallOutcome";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { LinkButton } from "../../../ui/controls";
import { NativeButton } from "../../../ui/native";
import { SettingRow } from "../rows/SettingRow";
import { SettingsBanner } from "../rows/SettingsBanner";
import { useEngineUpdates } from "./engineUpdates";
import { GEMINI_HOMEBREW_COMMAND, GEMINI_LOGIN_NOTE } from "./providerDetailFamily";

/** A finished update is announced for this long; a failed one stays until the next attempt. */
const DONE_SHOWN_MS = 10 * 60 * 1000;

/** The seconds an attempt took, at least one: "in 4 s" reads better than "in 0 s". */
export const tookSeconds = (outcome: InstallOutcome) =>
  Math.max(1, Math.round((Date.parse(outcome.finished_at) - Date.parse(outcome.started_at)) / 1000));

/** The kept outcomes of one engine and what the page should show of them. */
export function useInstallView(engine: EngineStatus) {
  const installs = useAsync(`engine-installs:${engine.id}`, (signal) => engineInstalls(engine.id, signal), { keep: true });
  const live = useEngineUpdates((state) => state.logs[engine.id]);
  const ended = useEngineUpdates((state) => state.ended[engine.id]);
  const running = useEngineUpdates((state) => engine.id in state.running) || engine.updating;
  const { reload } = installs;
  // An update that just ended is read again, so its outcome shows without a reload of the page.
  useEffect(() => { if (ended) reload(); }, [ended, reload]);
  const latest = installs.data?.outcomes.find((outcome) => outcome.kind !== "remove") ?? null;
  const fresh = latest !== null && (!latest.ok || Date.now() - Date.parse(latest.finished_at) < DONE_SHOWN_MS);
  const shown = running ? null : fresh ? latest : null;
  const installCommand = engine.install_command ?? installs.data?.install_command ?? null;
  return { running, shown, live: running ? live : undefined, vendorPage: installs.data?.vendor_page ?? null, installCommand, reload };
}

export type InstallView = ReturnType<typeof useInstallView>;

/** The command and the lines it printed. The last line is red when the attempt failed. */
export function InstallLog({ command, lines, failed }: { command: string | null; lines: string[]; failed?: boolean }) {
  if (!command && lines.length === 0) return null;
  return (
    <div className="pa-log" role="log" aria-label="Installer output">
      {command ? <span><b>$</b> {command}</span> : null}
      {lines.map((line, at) => <span key={`${at}:${line}`} className={failed && at === lines.length - 1 ? "bad" : undefined}>{line}</span>)}
    </div>
  );
}

/** What was copied for a person to send along: the reason, the command and the lines, all already hidden by the service. */
const details = (outcome: InstallOutcome) =>
  [outcome.reason, outcome.command ? `$ ${outcome.command}` : null, ...outcome.output].filter(Boolean).join("\n");

/** The banner above the version row: the failure with its way forward, or the finished update. */
export function InstallBanner({ engine, view }: { engine: EngineStatus; view: InstallView }) {
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const [again, setAgain] = useState(false);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(true);
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearTimeout(copiedTimer.current);
    };
  }, []);
  const outcome = view.shown;
  if (!outcome) return null;
  if (outcome.ok) {
    return (
      <SettingsBanner tone="info" icon={<Check size={16} aria-hidden />}>
        {outcome.kind === "install" ? "Installed" : "Updated to"} {outcome.to_version ?? engine.version ?? ""} in {tookSeconds(outcome)} s.
      </SettingsBanner>
    );
  }
  const retry = async () => {
    setAgain(true);
    setError(null);
    try {
      // A registry agent is installed again through the registry, not as a recommended version.
      if (outcome.kind === "install" && engine.id.startsWith("acp-")) await addRegistryEntry(engine.id.slice(4), undefined);
      else if (outcome.kind === "install" && !engine.installed && (engine.install_command || view.installCommand)) await api.installEngine(engine.id);
      else if (outcome.kind === "install") await api.installRecommended(engine.id);
      else await api.updateEngine(engine.id);
      await refreshEngines();
      view.reload();
    } catch (failure) { setError(toFailure(failure).message); } finally { setAgain(false); }
  };
  const copy = async () => {
    clearTimeout(copiedTimer.current);
    try {
      await navigator.clipboard.writeText(details(outcome));
      if (!mounted.current) return;
      setCopied(true);
      copiedTimer.current = setTimeout(() => {
        copiedTimer.current = undefined;
        if (mounted.current) setCopied(false);
      }, 1500);
    } catch {
      if (mounted.current) setCopied(false);
    }
  };
  return (
    <>
      <SettingsBanner tone="err" icon={<TriangleAlert size={16} aria-hidden />}
        actions={<><NativeButton size="sm" busy={again} onClick={() => void retry()}>Try again</NativeButton><NativeButton size="sm" onClick={() => void copy()}>{copied ? "Copied" : "Copy details"}</NativeButton></>}>
        Couldn’t {outcome.kind === "install" ? "install" : "update"} {engine.name}.{outcome.from_version ? ` It is still on ${outcome.from_version}.` : ""} {outcome.reason}
      </SettingsBanner>
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </>
  );
}

/** The log under the version row: live while the installer runs, then what the service kept. */
export function InstallBody({ view }: { view: InstallView }) {
  if (view.running) {
    return (
      <>
        {view.live ? <InstallLog command={view.live.command} lines={view.live.lines} /> : null}
        <p className="pa-cap">Updates can’t be cancelled mid-install. You can close this page while it runs.</p>
      </>
    );
  }
  const outcome = view.shown;
  return outcome ? <InstallLog command={outcome.command ?? null} lines={outcome.output} failed={!outcome.ok} /> : null;
}

/**
 * An engine that is not installed. When an official install command is available, offers
 * one-click install alongside the vendor's instructions page and an on-demand re-check.
 */
export function VendorInstall({ engine, view, checking, onCheck }: { engine: EngineStatus; view: InstallView; checking: boolean; onCheck(): void }) {
  const page = view.vendorPage;
  const installCommand = engine.install_command ?? view.installCommand;
  const isGemini = (engine.instance_of ?? engine.id) === "gemini";
  const offline = useConnection((state) => state.offline);
  const remote = useConnection((state) => state.remote);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const [installing, setInstalling] = useState(false);
  const [installError, setInstallError] = useState<string | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  const busy = installing || view.running;
  const install = async () => {
    if (busy) return;
    setInstalling(true);
    setInstallError(null);
    try {
      await api.installEngine(engine.id);
      await refreshEngines();
      if (mounted.current) view.reload();
    } catch (failure) {
      if (mounted.current) {
        setInstallError(toFailure(failure).message);
        view.reload();
      }
    } finally {
      if (mounted.current) setInstalling(false);
    }
  };
  // "Orbyn looks again when you come back": returning to the window checks once.
  useEffect(() => {
    const back = () => { if (!checking && !busy) onCheck(); };
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, [busy, checking, onCheck]);
  return (
    <>
      <SettingsBanner icon={<Info size={16} aria-hidden />} tone="info">{engine.name} isn’t installed on this computer.</SettingsBanner>
      <SettingRow title="Install"
        description={page
          ? `Install using ${engine.name}’s instructions (${page.domain}).`
          : `Install using ${engine.name}’s own instructions.`}
        note={isGemini ? (
          <>
            Or with Homebrew: <code>{GEMINI_HOMEBREW_COMMAND}</code>. {GEMINI_LOGIN_NOTE}
          </>
        ) : undefined}>
        {page ? <LinkButton small href={page.url} target="_blank" rel="noreferrer noopener">Open {engine.name}’s instructions · {page.domain}</LinkButton> : null}
      </SettingRow>
      <SettingRow
        title="After installing"
        description="Orbyn looks again when you come back, or on demand."
        error={installError && !(view.shown && !view.shown.ok) ? installError : undefined}
      >
        {installCommand ? (
          <NativeButton
            variant="primary"
            size="sm"
            aria-label={`Install ${engine.name}`}
            title={installCommand}
            busy={busy}
            disabled={busy || offline || remote}
            onClick={() => void install()}
          >
            {busy ? "Installing…" : `Install ${engine.name}`}
          </NativeButton>
        ) : null}
        <NativeButton size="sm" busy={checking} disabled={busy} onClick={onCheck}>Check again</NativeButton>
      </SettingRow>
    </>
  );
}
