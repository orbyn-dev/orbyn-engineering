import { Check, ChevronRight } from "lucide-react";
import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { EngineStatus } from "../../../api/types";
import type { ProviderEntry } from "../../../generated/ProviderEntry";
import {
  CLAUDE_CLI_NOTE,
  CLAUDE_SDK_NOTE,
  useClaudeEnginePath,
  type ClaudeEnginePath,
} from "../../../product/engines/claudePath";
import { useHostFor } from "../../enginehost";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { StatusPill } from "../../../ui/native";
import { HostChip } from "../engineHost/HostParts";
import { ClaudeRouterTokenRow } from "./claude/ClaudeRouterTokenRow";
import "./providersUnified.css";

/** The helper line under each Claude path, in the provider list and the engine picker. */
export { CLAUDE_CLI_NOTE, CLAUDE_SDK_NOTE };

export interface ClaudeCollapsibleRowProps {
  engine: EngineStatus;
  entry: ProviderEntry | undefined;
  openable: boolean;
  note: string | null;
  signedOutCommand: string | null;
  statusNode: ReactNode;
  labelsNode: ReactNode;
  inUseSwitch: ReactNode;
  onOpen(id: string): void;
}

const RUNTIME_PANEL_ID = "claude-runtime-panel";

/** Single collapsible Claude row with an inline SDK / CLI runtime path switcher. */
export function ClaudeCollapsibleRow({
  engine,
  entry: _entry,
  openable,
  note,
  signedOutCommand,
  statusNode,
  labelsNode,
  inUseSwitch,
  onOpen,
}: ClaudeCollapsibleRowProps) {
  const { path: claudePath, loaded, readError, choose } = useClaudeEnginePath();
  const [expanded, setExpanded] = useState(false);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const sdkRef = useRef<HTMLButtonElement>(null);
  const cliRef = useRef<HTMLButtonElement>(null);

  const disabled = !loaded || saving;

  const selectPath = async (next: ClaudeEnginePath) => {
    if (disabled || next === claudePath) return;
    setSaving(true);
    setSaveError(null);
    try {
      const result = await choose(next);
      if (!result.saved && result.error) setSaveError(result.error);
    } catch (failure) {
      setSaveError(failure instanceof Error ? failure.message : "Failed to save Claude runtime path.");
    } finally {
      setSaving(false);
    }
  };

  const onGroupKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step =
      event.key === "ArrowDown" || event.key === "ArrowRight"
        ? 1
        : event.key === "ArrowUp" || event.key === "ArrowLeft"
          ? -1
          : 0;
    if (!step) return;
    event.preventDefault();
    if (disabled) return;
    const next: ClaudeEnginePath = claudePath === "sdk" ? "cli" : "sdk";
    (next === "sdk" ? sdkRef : cliRef).current?.focus();
    void selectPath(next);
  };

  const alertMessage = saveError ?? readError;

  return (
    <>
      <div
        role="row"
        className={openable ? "set-tr set-tr-open" : "set-tr"}
        onClick={openable ? () => onOpen(engine.id) : undefined}
      >
        <span role="cell">
          <span
            className="set-mark set-mark-logo"
            title={engine.name}
            style={engine.accent ? { background: engine.accent, color: "#fff", borderColor: "transparent" } : undefined}
          >
            <ProviderLogo engine={engine} size={16} decorative />
          </span>
        </span>
        <span role="cell">
          <span className="prov-claude-head">
            {openable ? (
              <button
                type="button"
                className="set-row-open name"
                aria-label="Claude"
                onClick={(event) => {
                  event.stopPropagation();
                  onOpen(engine.id);
                }}
              >
                Claude
              </button>
            ) : (
              <span className="name">Claude</span>
            )}
            <button
              type="button"
              className="prov-claude-toggle"
              aria-expanded={expanded}
              aria-controls={expanded ? RUNTIME_PANEL_ID : undefined}
              aria-label={expanded ? "Collapse Claude runtime choices" : "Expand Claude runtime choices"}
              onClick={(event) => {
                event.stopPropagation();
                setExpanded((was) => !was);
              }}
            >
              <ChevronRight
                size={13}
                className={expanded ? "prov-chevron open" : "prov-chevron"}
                aria-hidden
              />
            </button>
            <StatusPill tone="idle" label={claudePath === "cli" ? "CLI" : "SDK"} className="prov-mode-badge" />
          </span>
          {note ? <span className="sub">{note}</span> : null}
          {signedOutCommand ? <span className="sub mono">{signedOutCommand}</span> : null}
        </span>
        <span role="cell" className="t3">
          {engine.version ?? ""}
        </span>
        <span role="cell" className="set-states">
          {statusNode}
          {claudePath === "sdk" ? <ClaudeHostChip engineId={engine.id} /> : null}
          {labelsNode}
        </span>
        <span role="cell" />
        <span role="cell" onClick={(event) => event.stopPropagation()}>
          {inUseSwitch}
        </span>
      </div>
      {expanded ? (
        <div role="row" id={RUNTIME_PANEL_ID} className="prov-claude-panel-row">
          <div
            role="cell"
            aria-colspan={6}
            className="prov-claude-panel"
            onClick={(event) => event.stopPropagation()}
          >
            <div
              role="radiogroup"
              aria-label="Claude runtime path"
              aria-busy={saving || undefined}
              className="prov-claude-choices"
              onKeyDown={onGroupKeyDown}
            >
              <button
                ref={sdkRef}
                type="button"
                role="radio"
                aria-checked={claudePath === "sdk"}
                aria-disabled={disabled || undefined}
                aria-label="Claude SDK"
                tabIndex={claudePath === "sdk" ? 0 : -1}
                className={claudePath === "sdk" ? "prov-claude-option is-selected" : "prov-claude-option"}
                onClick={() => void selectPath("sdk")}
              >
                <span className="prov-radio-dot" aria-hidden>
                  {claudePath === "sdk" ? <Check size={11} aria-hidden /> : null}
                </span>
                <span>
                  <span className="prov-claude-option-title">
                    Claude SDK
                    <StatusPill tone="idle" label="Default" />
                    <ClaudeHostChip engineId={engine.id} />
                  </span>
                  <span className="prov-claude-option-desc">{CLAUDE_SDK_NOTE}</span>
                </span>
              </button>
              <button
                ref={cliRef}
                type="button"
                role="radio"
                aria-checked={claudePath === "cli"}
                aria-disabled={disabled || undefined}
                aria-label="Claude CLI"
                tabIndex={claudePath === "cli" ? 0 : -1}
                className={claudePath === "cli" ? "prov-claude-option is-selected" : "prov-claude-option"}
                onClick={() => void selectPath("cli")}
              >
                <span className="prov-radio-dot" aria-hidden>
                  {claudePath === "cli" ? <Check size={11} aria-hidden /> : null}
                </span>
                <span>
                  <span className="prov-claude-option-title">Claude CLI</span>
                  <span className="prov-claude-option-desc">{CLAUDE_CLI_NOTE}</span>
                </span>
              </button>
            </div>
            {alertMessage ? (
              <p className="field-error prov-claude-error" role="alert">
                {alertMessage}
              </p>
            ) : null}
            <ClaudeRouterTokenRow engineId={engine.id} compact />
          </div>
        </div>
      ) : null}
    </>
  );
}

/** The SDK host state chip shown on the Claude row (when SDK is active) and on the SDK option. */
function ClaudeHostChip({ engineId }: { engineId: string }) {
  const host = useHostFor(engineId);
  return host ? <HostChip state={host.state} /> : null;
}
