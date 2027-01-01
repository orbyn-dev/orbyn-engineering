import { ChevronLeft, Search } from "lucide-react";
import { settingsLabel } from "../../settingsSearch";
import { Fragment, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { readTriagePlaybook } from "../../api";
import type { ServerInfo } from "../../../../generated/ServerInfo";
import { toFailure } from "../../../../lib/useAsync";
import { useUi, type ThemeChoice } from "../../../../product/state/ui";
import { Button, LinkButton } from "../../../../ui/controls";
import licenses from "../../licenses.json";
import { Segmented } from "../../../../ui/Segmented";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { PreferenceGroups } from "../../rows/PreferenceRows";
import { navigate } from "../../../../product/state/route";
import { AppDataNoticeButton, AppDataNoticePanel } from "../../../../product/dataNotice/AppDataNotice";
import { LogoTile } from "../../../../product/ui/Logo";
import { DRAFT_KEY, SCRATCH } from "../../../../product/state/draftStore";
import { THEME_PRESETS } from "../../../../styles/themes";
import { ENVIRONMENT_ICON_CHOICES } from "../../EnvironmentIcon";

/** Text the service chose: cut so no line grows the card. React escapes it; it is never markup. Each feature keeps its own copy of this cap. */
const plain = (text: string, max = 80): string => (text.length > max ? `${text.slice(0, max)}…` : text);

const PLATFORM_NAMES: Record<string, string> = { macos: "macOS", windows: "Windows", linux: "Linux" };

const THEME_BASE_CHOICES: { value: ThemeChoice; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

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

/** Restores focus to `element` only when nothing else owns focus, scrolling only if clipped. */
export function restoreLostFocus(element: HTMLElement | null): void {
  const active = document.activeElement;
  if (!element || (active && active !== document.body && active !== document.documentElement)) return;
  element.focus({ preventScroll: true });
  const scroller = element.closest(".settings-scroll") ?? document.scrollingElement;
  if (!(scroller instanceof HTMLElement)) {
    element.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    return;
  }
  const elRect = element.getBoundingClientRect();
  const scrollerRect = scroller === document.scrollingElement
    ? { top: 0, bottom: window.innerHeight }
    : scroller.getBoundingClientRect();
  const pad = Math.min(6, Math.max(0, (scrollerRect.bottom - scrollerRect.top - elRect.height) / 2));
  if (scrollerRect.bottom > scrollerRect.top && elRect.height > 0 && (elRect.top < scrollerRect.top + pad || elRect.bottom > scrollerRect.bottom - pad)) {
    element.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }
}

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
  const backRef = useRef<HTMLButtonElement>(null);
  const findInputRef = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    restoreLostFocus(backRef.current);
  }, []);
  const listLabel = list === "scripts" ? "App" : "Service";
  const rows = packageLists[list].filter((entry) => entry.name.toLowerCase().includes(filter.trim().toLowerCase()));
  return (
    <>
      <div className="set-back">
        <Button ref={backRef} small tone="quiet" icon={<ChevronLeft size={13} aria-hidden />} onClick={onBack}>System</Button>
        <h2 className="set-back-title">Open-source licences</h2>
      </div>
      <div className="set-licence-bar">
        <Segmented<"scripts" | "crates"> label="Licence list" value={list} onChange={setList}
          options={[{ value: "scripts", label: `App · ${packageLists.scripts.length}` }, { value: "crates", label: `Service · ${packageLists.crates.length}` }]} />
        <label className="set-find">
          <Search size={13} aria-hidden />
          <input ref={findInputRef} aria-label="Find a package" placeholder="Find a package" value={filter} onChange={(event) => setFilter(event.target.value)} />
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
      <div className={rows.length === 0 ? "set-licence-empty" : "sr-only"}>
        <span role="status" aria-live="polite" aria-atomic="true">
          {rows.length === 0 ? `No matching packages in ${listLabel}.` : ""}
        </span>
        {rows.length === 0 ? (
          <Button small onClick={() => { setFilter(""); findInputRef.current?.focus(); }}>Clear filter</Button>
        ) : null}
      </div>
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
    <SettingRow title={settingsLabel("maintenance-triage")} description="Opens a support draft for this version. Review it before sending.">
      <Button small onClick={() => void start()}>
        Start triage
      </Button>
    </SettingRow>
  );
}

export interface DownloadedUpdate {
  latest: string;
  error: string | null;
  disabled: boolean;
  later(): void;
  restart(): void;
}

/** Version & platform identity card at the top of System & About, with conditional downloaded-update actions. */
export function VersionCard({ info, update }: { info: ServerInfo | null; update: DownloadedUpdate | null }) {
  const platform = info?.platform ? (PLATFORM_NAMES[info.platform] ?? plain(info.platform)) : null;
  const version = info?.version ?? "";
  return (
    <>
      <div className="set-card set-version-card">
        <LogoTile size={40} />
        <div>
          <b>{version ? `Orbyn Engineering ${version}` : "Orbyn Engineering"}</b>
          {platform || update ? (
            <div className="t3 sub">
              {platform ? <span>{platform}</span> : null}
              {platform && update ? <span aria-hidden> · </span> : null}
              {update ? <span>Update {update.latest} downloaded</span> : null}
            </div>
          ) : null}
        </div>
        {update ? (
          <span className="set-card-end">
            <Button small tone="quiet" onClick={update.later}>Later</Button>
            <Button small tone="primary" disabled={update.disabled} onClick={update.restart}>Restart to update</Button>
          </span>
        ) : null}
      </div>
      {update?.error ? <p className="field-error" role="alert">{update.error}</p> : null}
    </>
  );
}

/** Support & legal rows on System & About: triage, licences, offline app data notice, and orbyn.dev. */
export function SupportLegalGroup({ onOpenLicences, viewLicencesRef }: {
  onOpenLicences(): void;
  viewLicencesRef?: RefObject<HTMLButtonElement | null>;
}) {
  const [notice, setNotice] = useState(false);
  return (
    <SettingGroup title="Support & legal">
      <TriageRow />
      <SettingRow title="Open-source licences">
        <Button ref={viewLicencesRef} small onClick={onOpenLicences}>View</Button>
      </SettingRow>
      <SettingRow title="App data notice" description="What this app stores, requests and keeps on this computer, and what is optional">
        <AppDataNoticeButton open={notice} onToggle={() => setNotice(!notice)} />
      </SettingRow>
      {notice ? <AppDataNoticePanel /> : null}
      <SettingRow title="orbyn.dev" description="Website, documentation and release notes">
        <LinkButton small href="https://orbyn.dev" target="_blank" rel="noopener noreferrer">Open</LinkButton>
      </SettingRow>
    </SettingGroup>
  );
}

/** What this environment publishes to every viewer of this computer. */
export function ThisDeviceGroup() {
  const themeChoices = [
    { value: "", label: "None" },
    ...THEME_BASE_CHOICES.map((choice) => ({ value: choice.value, label: choice.label })),
    ...THEME_PRESETS.map((preset) => ({ value: preset.id, label: preset.name })),
  ];
  return (
    <>
      <p className="setting-group-desc">Published to every viewer of this computer.</p>
      <PreferenceGroups groups={[{ title: "", rows: [
        { key: "default_theme", title: settingsLabel("maintenance-default-theme"), description: "The theme a viewer starts with", options: themeChoices },
        { key: "environment_icon", title: settingsLabel("maintenance-environment-icon"), description: "Shown next to this computer’s name", options: ENVIRONMENT_ICON_CHOICES },
      ] }]} />
    </>
  );
}
