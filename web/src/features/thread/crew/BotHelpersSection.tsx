import { Check, CloudOff, Info, Shield } from "lucide-react";
import { useRef, type KeyboardEvent } from "react";
import type { FlowSubagentRow } from "../../../generated/FlowSubagentRow";
import type { FlowSubagents } from "../../../generated/FlowSubagents";

export interface BotHelpersSectionProps {
  subagents?: FlowSubagents | null;
  helpers?: readonly FlowSubagentRow[];
}

type HelperTone = "is-ok" | "is-run" | "is-fail" | "is-muted";

interface NormalizedState {
  label: string;
  toneClass: HelperTone;
  done: boolean;
}

const ENGINE_DISPLAY_NAMES: Readonly<Record<string, string>> = {
  claude: "Claude",
  claude_sdk: "Claude",
  "claude-sdk": "Claude",
  "claude-code": "Claude",
  codex: "Codex",
  gemini: "Gemini",
  deepseek: "DeepSeek",
  opencode: "OpenCode",
};

function formatEngineName(engine: string | null | undefined): string | null {
  const trimmed = engine?.trim() ?? "";
  if (!trimmed) return null;
  const known = ENGINE_DISPLAY_NAMES[trimmed.toLowerCase()];
  if (known) return known;
  return trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
}

function sourceLabelOf(helper: FlowSubagentRow, forceLinkedFallback = false): string {
  if (helper.source === "crew") return "Crew helper";
  if (helper.source === "linked") return "Linked to thread";
  const engineName = formatEngineName(helper.engine);
  if (helper.source === "native") {
    return engineName ? `${engineName} activity` : "Engine activity";
  }
  if (forceLinkedFallback) return "Linked to thread";
  return engineName ? `${engineName} activity` : "Helper";
}

function normalizeHelperState(state: string | null | undefined): NormalizedState | null {
  const trimmed = state?.trim() ?? "";
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();
  if (lower === "completed" || lower === "succeeded" || lower === "done") {
    return { label: "Done", toneClass: "is-ok", done: true };
  }
  if (lower === "running" || lower === "working") {
    return { label: "Running", toneClass: "is-run", done: false };
  }
  if (lower === "failed" || lower === "error") {
    return { label: "Failed", toneClass: "is-fail", done: false };
  }
  if (lower === "stopped" || lower === "cancelled" || lower === "canceled" || lower === "interrupted") {
    return { label: "Stopped", toneClass: "is-muted", done: false };
  }
  if (lower === "waiting_approval" || lower === "awaiting_approval" || lower === "waiting on approval") {
    return { label: "Waiting on approval", toneClass: "is-muted", done: false };
  }
  const readable = trimmed.replace(/_/g, " ");
  return {
    label: readable.charAt(0).toUpperCase() + readable.slice(1),
    toneClass: "is-muted",
    done: false,
  };
}

function HelperRow({
  helper,
  forceLinkedFallback = false,
}: {
  helper: FlowSubagentRow;
  forceLinkedFallback?: boolean;
}) {
  const sourceLabel = sourceLabelOf(helper, forceLinkedFallback);
  const state = normalizeHelperState(helper.state);
  return (
    <div className="crew-helper-row">
      <div className="crew-helper-title">{helper.title}</div>
      <div className="crew-helper-meta">
        <span className="crew-helper-src">{sourceLabel}</span>
        {state ? (
          <span className={`crew-helper-state ${state.toneClass}`}>
            {state.done ? <Check size={11} aria-hidden /> : null}
            <span>{state.label}</span>
          </span>
        ) : null}
      </div>
    </div>
  );
}

/**
 * Selected-worker Helpers & Activity-unavailable disclosure inside the BotSessionPanel details drawer.
 * Strictly partitions attempt-scoped helpers from thread/session-scoped helpers and never shows
 * token counts, raw prompts, or private paths.
 */
export function BotHelpersSection({ subagents, helpers }: BotHelpersSectionProps) {
  const detailsRef = useRef<HTMLDetailsElement>(null);
  const list = helpers ?? [];
  const attemptHelpers = list.filter((helper) => helper.scope !== "session");
  const sessionHelpers = list.filter((helper) => helper.scope === "session");

  if (attemptHelpers.length === 0 && sessionHelpers.length === 0) {
    if (subagents !== "not_reported") return null;
    return (
      <div className="crew-helpers-unavail" role="status">
        <div className="crew-helpers-unavail-hd">
          <CloudOff size={14} aria-hidden />
          <span>Activity unavailable</span>
        </div>
        <p className="crew-helpers-unavail-copy">
          This engine or snapshot does not report confirmed helper links.
        </p>
        <div className="crew-helpers-note">
          <Info size={12} aria-hidden />
          <span>Existing summary and commit details remain available.</span>
        </div>
      </div>
    );
  }

  const handleSummaryKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    if (event.repeat) return;
    if (detailsRef.current) {
      detailsRef.current.open = !detailsRef.current.open;
    }
  };

  return (
    <div className="crew-helpers-stack">
      {attemptHelpers.length > 0 ? (
        <details ref={detailsRef} className="crew-helpers-disc">
          <summary className="crew-helpers-sum" onKeyDown={handleSummaryKeyDown}>
            <span className="crew-helpers-tri" aria-hidden="true">▸</span>
            <span className="crew-helpers-title">{`Helpers (${attemptHelpers.length})`}</span>
            <span className="crew-helpers-meta">Confirmed by task ID</span>
          </summary>
          <div className="crew-helpers-body">
            {attemptHelpers.map((helper, index) => (
              <HelperRow
                key={`${helper.title}:${helper.engine}:${helper.source ?? "none"}:${index}`}
                helper={helper}
              />
            ))}
            <div className="crew-helpers-note">
              <Shield size={12} aria-hidden />
              <span>Earlier attempt helpers never leak into the next attempt.</span>
            </div>
          </div>
        </details>
      ) : null}

      {sessionHelpers.length > 0 ? (
        <div className="crew-thread-helpers">
          <div className="crew-thread-helpers-hd">
            <span className="crew-thread-helpers-title">{`Thread helpers (${sessionHelpers.length})`}</span>
            <span className="crew-helpers-blue-pill">Linked to thread</span>
          </div>
          <div className="crew-helpers-body">
            {sessionHelpers.map((helper, index) => (
              <HelperRow
                key={`${helper.title}:${helper.engine}:session:${index}`}
                helper={helper}
                forceLinkedFallback
              />
            ))}
          </div>
          {attemptHelpers.length === 0 ? (
            <>
              <div className="crew-helpers-muted-box">
                <span>Attempt helpers</span>
                <span className="crew-helpers-mono">Not attached</span>
              </div>
              <div className="crew-helpers-note">
                <Info size={12} aria-hidden />
                <span>Kept at thread level; not attached to a specific attempt.</span>
              </div>
            </>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
