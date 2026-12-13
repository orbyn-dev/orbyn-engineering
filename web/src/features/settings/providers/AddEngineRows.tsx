import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { Button } from "../../../ui/controls";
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
    <Button
      small
      aria-label={`Install ${name}`}
      title={command}
      busy={busy}
      disabled={installingIds.size > 0 || offline || remote}
      onClick={() => onInstall(id)}
    >
      {busy ? "Installing…" : "Install"}
    </Button>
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
            <span className="prov-preview-pill">Preview</span>
          </span>
        ) : (
          <span className="name">{name}</span>
        )}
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
          <span className="set-pill err">Error</span>
        ) : (
          <span className={isCantStart ? "set-pill err" : "set-pill dot"}>
            {isCantStart ? LABEL_TEXT.cant_start : emptyLabel}
          </span>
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
        ) : null}
      </span>
    </div>
  );
}
