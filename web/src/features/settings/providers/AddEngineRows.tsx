import type { AcpRegistryEntry, EngineStatus } from "../../../api/types";
import { isPreviewProvider, ProviderLogo } from "../../../product/ui/ProviderLogo";
import { NativeButton, StatusPill, type StatusPillTone } from "../../../ui/native";
import { GEMINI_HOMEBREW_COMMAND, GEMINI_LOGIN_NOTE } from "./providerDetailFamily";
import { LABEL_TEXT } from "./providerLabels";

/** Extra install/login guidance shown only for Gemini when not installed yet. */
export function ProviderSetupSubline({ id }: { id: string }) {
  if (id !== "gemini") return null;
  return (
    <>
      <br />
      <span className="sub">
        Homebrew: <span className="mono">{GEMINI_HOMEBREW_COMMAND}</span> · {GEMINI_LOGIN_NOTE}
      </span>
    </>
  );
}

/** One-click install button for a missing provider with an official install command. */
export function InstallProviderButton({
  id,
  name,
  command,
  installingIds,
  offline,
  remote,
  onInstall,
}: {
  id: string;
  name: string;
  command: string;
  installingIds: ReadonlySet<string>;
  offline: boolean;
  remote: boolean;
  onInstall(id: string): void;
}) {
  const busy = installingIds.has(`provider:${id}`);
  return (
    <NativeButton
      size="sm"
      aria-label={`Install ${name}`}
      title={command}
      busy={busy}
      disabled={installingIds.size > 0 || offline || remote}
      onClick={() => onInstall(id)}
    >
      {busy ? "Installing…" : "Install"}
    </NativeButton>
  );
}

/** Shared row for a supported or catalog provider that is not yet registered/installed. */
export function MissingProviderRow({
  id,
  name,
  preview,
  note,
  isCantStart,
  emptyLabel,
  installCommand,
  installError,
  installingIds,
  offline,
  remote,
  onInstall,
  onRecheck,
  rechecking,
}: {
  id: string;
  name: string;
  preview?: boolean;
  note: string | null;
  isCantStart: boolean;
  emptyLabel: string;
  installCommand: string | null;
  installError: string | undefined;
  installingIds: ReadonlySet<string>;
  offline: boolean;
  remote: boolean;
  onInstall(id: string): void;
  onRecheck?(): void;
  rechecking?: boolean;
}) {
  return (
    <div role="row" className="set-tr">
      <span role="cell">
        <span className="set-mark set-mark-logo" title={name}>
          <ProviderLogo provider={id} size={16} decorative />
        </span>
      </span>
      <span role="cell">
        {preview ? (
          <span className="prov-name-row">
            <span className="name">{name}</span>
            <StatusPill tone="preview" label="Preview" />
          </span>
        ) : (
          <span className="name">{name}</span>
        )}
        {id === "deepseek" ? (
          <>
            <br />
            <span className="sub mono" title="DeepSeek Harness (dsh) over ACP">dsh · ACP</span>
          </>
        ) : null}
        {installError ? (
          <>
            <br />
            <span className="sub field-error" role="alert">{installError}</span>
          </>
        ) : note ? (
          <>
            <br />
            <span className={isCantStart ? "sub field-error" : "sub"} role={isCantStart ? "alert" : undefined}>
              {note}
            </span>
          </>
        ) : null}
        {!installError && !isCantStart ? <ProviderSetupSubline id={id} /> : null}
      </span>
      <span role="cell" className="eh-chips">
        {installError ? (
          <StatusPill tone="failed" label="Error" />
        ) : (
          <StatusPill
            tone={isCantStart ? "failed" : "idle"}
            label={isCantStart ? LABEL_TEXT.cant_start : emptyLabel}
          />
        )}
      </span>
      <span role="cell" className="row-actions prov-add-actions">
        {installCommand ? (
          <InstallProviderButton
            id={id}
            name={name}
            command={installCommand}
            installingIds={installingIds}
            offline={offline}
            remote={remote}
            onInstall={onInstall}
          />
        ) : onRecheck ? (
          <NativeButton
            size="sm"
            variant="ghost"
            aria-label={`Recheck ${name}`}
            busy={rechecking}
            onClick={onRecheck}
          >
            Recheck
          </NativeButton>
        ) : null}
      </span>
    </div>
  );
}

const HOW_PILL: Record<string, { pill: string; line: string }> = {
  binary: { pill: "Binary", line: "Checksummed binary" },
  npx: { pill: "npx", line: "Runs with npx · downloads when you start it" },
  uvx: { pill: "uvx", line: "Runs with uvx · downloads when you start it" },
};

/** One ACP registry row inside Add provider, with Install, Open, or Manage (Update / Sign in). */
export function RegistryProviderRow({
  entry,
  linked,
  linkedState,
  linkedOpenable,
  installingIds,
  installError,
  offline,
  onInstall,
  onOpen,
  onOpenRegistry,
}: {
  entry: AcpRegistryEntry;
  linked: EngineStatus | undefined;
  linkedState: { pill: { tone: StatusPillTone; label: string }; error: string | null } | null;
  linkedOpenable: boolean;
  installingIds: ReadonlySet<string>;
  installError: string | undefined;
  offline: boolean;
  onInstall(entry: AcpRegistryEntry): void;
  onOpen(id: string): void;
  onOpenRegistry?(): void;
}) {
  const how = HOW_PILL[entry.installable[0] ?? ""];
  const busy = installingIds.has(entry.id);
  const installLocked = installingIds.size > 0;
  return (
    <div role="row" className="set-tr">
      <span role="cell">
        <span className="set-mark set-mark-logo" title={entry.name}>
          <ProviderLogo engine={linked ?? { id: entry.engine ?? entry.id, name: entry.name }} size={16} decorative />
        </span>
      </span>
      <span role="cell">
        <span className="prov-name-row">
          <span className="name">{entry.name}</span>
          {isPreviewProvider(linked ?? { id: entry.engine ?? entry.id, name: entry.name }) ? <StatusPill tone="preview" label="Preview" /> : null}
        </span>
        {(entry.engine ?? entry.id) === "deepseek" ? (
          <>
            <br />
            <span className="sub mono" title="DeepSeek Harness (dsh) over ACP">dsh · ACP</span>
          </>
        ) : null}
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
          <StatusPill tone="failed" label="Error" />
        ) : linkedState ? (
          <StatusPill tone={linkedState.pill.tone} label={linkedState.pill.label} />
        ) : entry.engine ? (
          <StatusPill tone="done" label="Found" />
        ) : (
          <>
            <StatusPill tone="idle" label="Not found" />
            <StatusPill tone="idle" label={how ? how.pill : "Not available"} />
          </>
        )}
      </span>
      <span role="cell" className="row-actions prov-add-actions">
        {!entry.engine && entry.installable.length > 0 ? (
          <NativeButton
            size="sm"
            aria-label={`Install ${entry.name}`}
            busy={busy}
            disabled={installLocked || offline}
            onClick={() => onInstall(entry)}
          >
            {busy ? "Installing…" : "Install"}
          </NativeButton>
        ) : !entry.engine ? (
          <span className="t3">Can’t be installed here</span>
        ) : (
          <>
            {linkedOpenable && linked ? (
              <NativeButton size="sm" aria-label={`Open ${entry.name}`} onClick={() => onOpen(linked.id)}>Open</NativeButton>
            ) : null}
            {onOpenRegistry ? (
              <NativeButton size="sm" variant="ghost" aria-label={`Manage ${entry.name} in ACP registry`} onClick={onOpenRegistry}>
                Manage
              </NativeButton>
            ) : null}
          </>
        )}
      </span>
    </div>
  );
}
