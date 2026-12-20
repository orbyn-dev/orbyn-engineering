import { ChevronLeft, Search } from "lucide-react";
import { settingsLabel } from "../settingsSearch";
import { Fragment, useRef, useState } from "react";
import { api, readTriagePlaybook } from "../api";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, LinkButton } from "../../../ui/controls";
import licenses from "../licenses.json";
import { Segmented } from "../../../ui/Segmented";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { navigate } from "../../../product/state/route";
import { AppDataNoticeButton, AppDataNoticePanel } from "../../../product/dataNotice/AppDataNotice";
import { LogoTile } from "../../../product/ui/Logo";
import { DRAFT_KEY, SCRATCH } from "../../../product/state/draftStore";
import { Toggle } from "./parts";

/** Text the service chose: cut so no line grows the card. React escapes it; it is never markup. Each feature keeps its own copy of this cap. */
const plain = (text: string, max = 80): string => (text.length > max ? `${text.slice(0, max)}…` : text);

const PLATFORM_NAMES: Record<string, string> = { macos: "macOS", windows: "Windows", linux: "Linux" };


/** A licence file a package ships, kept whole: the copyright statement and the licence text. */
interface Notice {
  file: string;
  text: string;
}

/** A package on the About list. `notices` is absent when the installed package ships no licence file. */
interface PackageLicence {
  name: string;
  version: string;
  license: string;
  notices?: Notice[];
}

/** Both lists of direct dependencies, with each package's complete notices (`npm run licenses` writes them). */
const packageLists: { scripts: PackageLicence[]; crates: PackageLicence[] } = licenses;

/**
 * The two lists of open-source packages, one for the interface and one for the service.
 *
 * A package that ships a licence file shows Read: the whole notice opens under its row, so the copyright
 * statement and the licence text travel with the app instead of only an SPDX identifier. SIL OFL 1.1
 * condition 2 keeps a redistributed font's notice with it, and the interface ships two Fontsource fonts.
 */
export function LicenceLists({ onBack }: { onBack(): void }) {
  const [list, setList] = useState<"scripts" | "crates">("scripts");
  const [filter, setFilter] = useState("");
  const [opened, setOpened] = useState<string | null>(null);
  const rows = packageLists[list].filter((entry) => entry.name.toLowerCase().includes(filter.trim().toLowerCase()));
  return (
    <>
      <div className="set-back">
        <Button small tone="quiet" icon={<ChevronLeft size={13} aria-hidden />} onClick={onBack}>About</Button>
        <h2 className="set-back-title">Open-source licences</h2>
      </div>
      <div className="set-licence-bar">
        <Segmented<"scripts" | "crates"> label="Licence list" value={list} onChange={setList}
          options={[{ value: "scripts", label: `App · ${packageLists.scripts.length}` }, { value: "crates", label: `Service · ${packageLists.crates.length}` }]} />
        <label className="set-find">
          <Search size={13} aria-hidden />
          <input aria-label="Find a package" placeholder="Find a package" value={filter} onChange={(event) => setFilter(event.target.value)} />
        </label>
      </div>
      <div className="set-tbl-scroll">
        <div className="set-tbl set-licences-tbl" role="table" aria-label="Packages">
          <div className="set-tr h" role="row">
            <span role="columnheader">Package</span><span role="columnheader">Version</span><span role="columnheader">Licence</span>
          </div>
          {rows.map((entry, index) => {
            const key = `${list}:${entry.name}@${entry.version}`;
            const shown = opened === key;
            const notices = entry.notices ?? [];
            const panel = `licence-notice-${index}`;
            return (
              <Fragment key={key}>
                <div role="row" className="set-tr">
                <span role="cell">{entry.name}</span>
                <span role="cell" className="t3">{entry.version}</span>
                <span role="cell" className="t3 set-licence-cell">
                  <span>{entry.license}</span>
                  {notices.length === 0 ? null : (
                    <button type="button" className="set-link" aria-expanded={shown}
                      aria-controls={shown ? panel : undefined}
                      aria-label={`${shown ? "Hide" : "Read"} the ${entry.license} notice for ${entry.name}`}
                      onClick={() => setOpened(shown ? null : key)}>
                      {shown ? "Hide" : "Read"}
                    </button>
                  )}
                </span>
              </div>
              {shown ? (
                <div role="row" className="set-notice" id={panel}>
                  <div role="cell">
                    {notices.map((notice) => (
                      <div key={notice.file} className="set-notice-doc">
                        <span className="set-notice-file">{notice.file}</span>
                        <pre tabIndex={0} role="region" aria-label={`${entry.name} ${notice.file} licence text`}>{notice.text}</pre>
                      </div>
                    ))}
                  </div>
                </div>
              ) : null}
              </Fragment>
            );
          })}
        </div>
      </div>
    </>
  );
}

/** Whether the service looks for an app update on its own. Nothing is applied without a click. */
function AutomaticUpdateChecks() {
  const settings = useAsync("server-settings", (signal) => api.settings(signal), { keep: true });
  const [error, setError] = useState<string | null>(null);
  return (
    <>
      <Toggle
        title={settingsLabel("about-check-for-updates-automatically")}
        on={settings.data?.background_update_checks !== false}
        set={(on) => {
          if (!settings.data) return;
          void api.updateSettings((current) => ({ ...current, background_update_checks: on })).then(settings.setData, (failure: unknown) => setError(toFailure(failure).message));
        }}
      />
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </>
  );
}

/** Opens a draft holding the service's triage playbook; the person picks an agent and sends it. */
function TriageRow() {
  const pushToast = useUi((state) => state.pushToast);
  const start = async () => {
    try {
      const playbook = await readTriagePlaybook();
      useUi.getState().setDraft(DRAFT_KEY, playbook.prompt);
      navigate({ name: "new", projectId: SCRATCH });
    } catch (failure) {
      pushToast(`Couldn't start triage: ${toFailure(failure).message}`);
    }
  };
  return (
    <SettingRow title={settingsLabel("about-triage")} description="Starts a thread with a support playbook for this version. Nothing is sent until you send it.">
      <Button small onClick={() => void start()}>
        Start triage
      </Button>
    </SettingRow>
  );
}

/** The agent CLIs Orbyn found and their versions, with a re-check. */
function AgentClis() {
  const engines = useWorkspace((state) => state.engines.data);
  const refresh = useWorkspace((state) => state.refreshEngines);
  const [checking, setChecking] = useState(false);
  const found = (engines ?? []).filter((engine) => !engine.instance_of && engine.installed && engine.version);
  if (found.length === 0) return null;
  return (
    <SettingRow title="Agent CLIs" description={found.map((engine) => `${engine.name} ${engine.version}`).join(" · ")}>
      <Button small busy={checking} onClick={() => { setChecking(true); void api.refreshEngines().then(refresh).finally(() => setChecking(false)); }}>Check</Button>
    </SettingRow>
  );
}

/** The app update, once downloaded: the card says so and offers a restart, as Maintenance does. Later hides it until the page opens again. */
function useDownloadedUpdate() {
  const app = useWorkspace((state) => state.updates.data?.app);
  const [later, setLater] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const submitting = useRef(false);
  const done = !!app?.latest && (app.phase === "ready" || app.phase === "installing");
  if (!done || later) return null;
  return {
    latest: app.latest,
    error,
    disabled: pending || app.phase === "installing" || !app.can_apply,
    later: () => setLater(true),
    restart: () => {
      if (submitting.current || !app.release_id || !app.can_apply || app.phase !== "ready") return;
      submitting.current = true;
      setPending(true);
      setError(null);
      void api.applyAppUpdate({ release_id: app.release_id, operation: app.operation ?? 0 })
        .catch((problem: unknown) => setError(toFailure(problem).message))
        .finally(() => { submitting.current = false; setPending(false); });
    },
  };
}

export function AboutSection() {
  const info = useAsync("about-info", (signal) => api.info(signal), { keep: true });
  const [licences, setLicences] = useState(false);
  const [notice, setNotice] = useState(false);
  const update = useDownloadedUpdate();
  if (licences) return <LicenceLists onBack={() => setLicences(false)} />;
  return (
    <>
      <div className="set-card">
        <LogoTile size={40} />
        <div>
          <b>Orbyn Engineering {info.data?.version ?? ""}</b>
          {update ? <><br /><span className="t3 sub">Update {update.latest} downloaded</span></> : null}
        </div>
        {update ? (
          <span className="set-card-end">
            <Button small tone="quiet" onClick={update.later}>Later</Button>
            <Button small tone="primary" disabled={update.disabled} onClick={update.restart}>Restart to update</Button>
          </span>
        ) : null}
      </div>
      {update?.error ? <p className="field-error" role="alert">{update.error}</p> : null}
      <PreferenceGroups groups={[{ title: "", rows: [{
        key: "app_update_mode",
        title: settingsLabel("about-app-update-mode"),
        description: "Whether Orbyn installs app updates on its own. Automatic installs while Orbyn is idle; Notify and Off wait for you.",
        segmented: true,
        options: [
          { value: "automatic", label: "Automatic" },
          { value: "notify", label: "Notify me" },
          { value: "off", label: "Off" },
        ],
      }] }]} />
      <SettingGroup>
        {info.data ? (
          <SettingRow title="Platform">
            <span className="t3">{PLATFORM_NAMES[info.data.platform] ?? plain(info.data.platform)}</span>
          </SettingRow>
        ) : null}
        <AutomaticUpdateChecks />
        <AgentClis />
        <TriageRow />
        <SettingRow title="Open-source licences">
          <Button small onClick={() => setLicences(true)}>View</Button>
        </SettingRow>
        <SettingRow title="App data notice" description="What this app stores, requests and keeps on this computer, and what is optional">
          <AppDataNoticeButton open={notice} onToggle={() => setNotice(!notice)} />
        </SettingRow>
        {notice ? <AppDataNoticePanel /> : null}
        <SettingRow title="orbyn.dev" description="Website, documentation and release notes">
          <LinkButton small href="https://orbyn.dev" target="_blank" rel="noopener noreferrer">Open</LinkButton>
        </SettingRow>
      </SettingGroup>
    </>
  );
}
