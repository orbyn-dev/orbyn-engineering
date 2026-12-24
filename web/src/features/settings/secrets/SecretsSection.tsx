import { Lock, MoreHorizontal, Plus } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { RedactionFormat } from "../../../generated/RedactionFormat";
import type { RedactionPattern } from "../../../generated/RedactionPattern";
import type { RedactionSettings } from "../../../generated/RedactionSettings";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { routeHref } from "../../../product/state/route";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { Button, IconButton } from "../../../ui/controls";
import { ToggleSwitch } from "../../../ui/native";
import { useCrewFlag } from "../../crew";
import {
  changeSecretFormat,
  changeSecretProject,
  changeSecretSurfaces,
  deleteSecretPattern,
  readSecrets,
} from "../api";
import { RedactionLedger } from "../../panels";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { SettingsBanner } from "../rows/SettingsBanner";
import { PatternDialog } from "./PatternDialog";
import { ProjectsOffDialog } from "./ProjectsOffDialog";
import "./Secrets.css";

const plural = (label: string) => (label.includes("values") ? label : `${label}s`);

/** What turning a format off changes, in words. */
const lookLike = (format: RedactionFormat) =>
  format.id === "named_value" ? "Environment values named like a secret" : `Values that look like ${plural(format.label)}`;


const appliesTo = (pattern: RedactionPattern) => (pattern.applies_to === "anywhere" ? "Anywhere" : "Environment values");

/** A disclosure that opens when settings search reveals a row inside it. */
function RevealDetails({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    const node = ref.current;
    if (!node) return;
    const open = () => { node.open = true; };
    node.addEventListener("reveal-setting", open);
    return () => node.removeEventListener("reveal-setting", open);
  }, []);
  return <details ref={ref} className="secrets-disclosure">{children}</details>;
}

/** Settings › Secrets: where values are hidden, the formats Orbyn recognises and the person's own patterns. */
export function SecretsSection() {
  const crewOn = useCrewFlag();
  const read = useAsync("settings-secrets", (signal) => readSecrets(signal), { keep: true });
  const [latest, setLatest] = useState<RedactionSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [turningOff, setTurningOff] = useState<RedactionFormat | null>(null);
  const [projects, setProjects] = useState(false);
  const [editing, setEditing] = useState<{ pattern: RedactionPattern | null } | null>(null);
  const [removing, setRemoving] = useState<RedactionPattern | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; pattern: RedactionPattern } | null>(null);
  const settings = latest ?? read.data;

  const write = async (change: Promise<RedactionSettings>) => {
    setError(null);
    try {
      setLatest(await change);
    } catch (failure) {
      setError(toFailure(failure).message);
      throw failure;
    }
  };
  const quiet = (change: Promise<RedactionSettings>) => write(change).catch(() => undefined);

  if (!settings) {
    return (
      <>
        {read.error ? (
          <SettingsBanner tone="err" actions={<Button small onClick={read.reload}>Try again</Button>}>
            Secrets could not be read. {read.error.message}
          </SettingsBanner>
        ) : (
          <p className="muted" role="status">Loading…</p>
        )}
      </>
    );
  }

  const enabledFormats = settings.formats.filter((format) => format.enabled).length;

  // Terminal blocks are masked by the service: crates/orbyn-core/src/host/blocks/store.rs, test `a_secret_printed_across_two_reads_is_never_stored_or_answered`.
  return (
    <>
      <p className="secrets-intro">
        {crewOn
          ? "Automatically hides API keys and secrets in terminal output, Crew records, and agent inputs."
          : "Automatically hides API keys and secrets in terminal output and agent inputs."}
      </p>
      <p className="secrets-providers-note">
        OS keychain API keys and external CLI credentials live in{" "}
        <a href={routeHref({ name: "settings", section: "providers" })}>Settings › Providers &amp; Models</a>;
        use <strong>Vault › API tokens</strong> for reusable project and workflow tokens.
      </p>
      {error ? <SettingsBanner tone="err">{error}</SettingsBanner> : null}
      <SettingGroup title="Where values are hidden">
        <SettingRow
          title="Terminal blocks"
          description="Replaced by a grey mask."
        >
          <ToggleSwitch
            checked={settings.terminal}
            onChange={(checked) => void quiet(changeSecretSurfaces({ terminal: checked }))}
            label="Terminal blocks"
            className="setting-toggle-bare"
          />
        </SettingRow>
        <SettingRow
          title="Projects with redaction off"
          description={
            settings.projects_off.length
              ? `${settings.projects_off.map((project) => project.name).join(", ")}. Agents read their real values; other projects mask sent text and text attachments up to 1 MiB (images and direct engine reads stay unmasked).`
              : "None. Redaction is on in every project — masks sent text and text attachments up to 1 MiB; images and direct engine reads stay unmasked."
          }
        >
          <Button small onClick={() => setProjects(true)}>Manage</Button>
        </SettingRow>
        {crewOn ? (
          <p className="secrets-crew-note">
            <Lock size={13} aria-hidden />
            <span>Crew ledger and Crew objects always block all recognised formats in every project.</span>
          </p>
        ) : null}
      </SettingGroup>

      <SettingGroup
        title="Your patterns"
        description={
          crewOn
            ? "Applies to Crew ledger reads (including old rows), agent inputs, and terminal blocks."
            : "Applies to agent inputs and terminal blocks."
        }
      >
        {settings.patterns.length ? (
          <div className="set-tbl" role="table" aria-label="Your patterns">
            <div role="row" className="set-tr h secrets-cols">
              <span role="columnheader">Name</span>
              <span role="columnheader">Type</span>
              <span role="columnheader">Applies to</span>
              <span />
            </div>
            {settings.patterns.map((pattern) => (
              <div key={pattern.id} role="row" className="set-tr secrets-cols">
                <span role="cell" className="name">{pattern.name}</span>
                <span role="cell">{pattern.kind === "text" ? "Text" : "Regular expression"}</span>
                <span role="cell">{appliesTo(pattern)}</span>
                <span role="cell">
                  <IconButton
                    label={`Menu for ${pattern.name}`}
                    aria-haspopup="menu"
                    onClick={(event) => {
                      const box = event.currentTarget.getBoundingClientRect();
                      setMenu({ x: box.left, y: box.bottom + 4, pattern });
                    }}
                  >
                    <MoreHorizontal size={14} aria-hidden />
                  </IconButton>
                </span>
              </div>
            ))}
          </div>
        ) : null}
        <div className="secrets-add">
          <Button small icon={<Plus size={13} aria-hidden />} onClick={() => setEditing({ pattern: null })}>Add pattern</Button>
        </div>
      </SettingGroup>

      <RevealDetails>
        <summary>Built-in formats ({enabledFormats} on)</summary>
        <SettingGroup
          title="Recognised formats"
          description={
            crewOn
              ? "They apply to terminal blocks and to what agents read. Crew uses every format whatever is set here."
              : "They apply to terminal blocks and to what agents read."
          }
        >
          {settings.formats.map((format) => (
            <SettingRow key={format.id} title={format.label} description={format.example}>
              <ToggleSwitch
                checked={format.enabled}
                onChange={(checked) => (checked ? void quiet(changeSecretFormat(format.id, true)) : setTurningOff(format))}
                label={format.label}
                className="setting-toggle-bare"
              />
            </SettingRow>
          ))}
        </SettingGroup>
      </RevealDetails>

      <RevealDetails>
        <summary>Recent redaction log</summary>
        <SettingGroup
          ariaLabel="Recent redaction log"
          description={crewOn ? "Crew and settings records. Masked values can’t be revealed." : "Settings records. Masked values can’t be revealed."}
        >
          <RedactionLedger showLockBadge={false} title={null} />
        </SettingGroup>
      </RevealDetails>

      <Presence>
        {menu ? (
          <Menu
            x={menu.x}
            y={menu.y}
            label="Pattern actions"
            onClose={() => setMenu(null)}
            items={[
              { label: "Edit", onSelect: () => setEditing({ pattern: menu.pattern }) },
              { label: "Remove", destructive: true, onSelect: () => setRemoving(menu.pattern) },
            ]}
          />
        ) : null}
      </Presence>

      {turningOff ? (
        <ConfirmDialog
          title={`Turn off ${plural(turningOff.label)}?`}
          confirmLabel="Turn off"
          cancelFocus
          onConfirm={() => write(changeSecretFormat(turningOff.id, false))}
          onClose={() => setTurningOff(null)}
        >
          <p>
            {lookLike(turningOff)} will appear in terminal blocks and agent inputs. Values already hidden stay hidden.
          </p>
        </ConfirmDialog>
      ) : null}
      {projects ? (
        <ProjectsOffDialog
          off={settings.projects_off}
          onChange={(id, redaction) => write(changeSecretProject(id, redaction))}
          onClose={() => setProjects(false)}
        />
      ) : null}
      {editing ? (
        <PatternDialog
          pattern={editing.pattern}
          limits={settings.limits}
          onSaved={setLatest}
          onClose={() => setEditing(null)}
        />
      ) : null}
      {removing ? (
        <ConfirmDialog
          title={`Remove ${removing.name}?`}
          confirmLabel="Remove"
          tone="danger"
          cancelFocus
          onConfirm={() => write(deleteSecretPattern(removing.id))}
          onClose={() => setRemoving(null)}
        >
          <p>Values that match it will no longer be hidden.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
