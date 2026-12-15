import { Loader2 } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import type { EngineLimits, EngineStatus, LimitsOverview } from "../../api/types";
type LimitWindow = EngineLimits["windows"][number];
import { NativeButton, StatusPill } from "../../ui/native";
import { ProviderLogo } from "../../product/ui/ProviderLogo";
import { routeHref } from "../../product/state/route";
import { formatBilledCents } from "./usageModel";
import "./support/usageLimitsHead.css";
import { ClaudeResetCredits } from "./support/ClaudeResetCredits";

/** How long Limits may load before the page stops waiting for the engine. */
export const LIMITS_WAIT_MS = 8000;

/** The one engine whose window Orbyn reads. Every other engine reads Not reported (usage-claude-windows). */
const WINDOW_ENGINE = "codex";

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const two = (n: number) => String(n).padStart(2, "0");

/** Canonical short labels for Grok Build (Cursor) quota windows. */
const CURSOR_WINDOW_LABELS: Record<string, string> = {
  totalPercentUsed: "Total",
  autoPercentUsed: "Auto",
  apiPercentUsed: "API",
};

/** The window's name: Codex maps durations ("5-hour window", "Weekly limit"); Cursor uses short labels; other engines keep descriptive labels. */
function windowName(label: string, minutes: number | null | undefined, id?: string, engineId?: string): string {
  if (id && id in CURSOR_WINDOW_LABELS) return CURSOR_WINDOW_LABELS[id]!;
  if (engineId && engineId !== WINDOW_ENGINE && engineId !== "cursor" && label.trim() !== "") return label.trim();
  const m = minutes === null || minutes === undefined ? null : Number(minutes);
  if (m === 10080) return "Weekly limit";
  if (m && m >= 1440 && m % 1440 === 0) return `${m / 1440}-day window`;
  if (m && m >= 60 && m % 60 === 0) return `${m / 60}-hour window`;
  return label;
}

/** "Resets in 38 min", "Resets in 1 h 02 min", and past a day "Resets Mon 9 Nov"; the clock time sits on the right. */
export function resetText(iso: string | null, now = Date.now()): { sub: string; at: string } | null {
  if (!iso) return null;
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return null;
  const date = `${DAYS[at.getDay()]} ${at.getDate()} ${MONTHS[at.getMonth()]}`;
  const minutes = Math.max(0, Math.round((at.getTime() - now) / 60_000));
  if (minutes >= 24 * 60) return { sub: `Resets ${date}`, at: `Resets ${date}` };
  const left = minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${two(minutes % 60)} min`;
  return { sub: `Resets in ${left}`, at: `Resets ${two(at.getHours())}:${two(at.getMinutes())}` };
}

function NotReportedRow({ label, note }: { label: string; note?: string }) {
  return (
    <div className="limit-win limit-win-plain">
      <div>
        <b>{label}</b>
        {note ? <small>{note}</small> : null}
      </div>
      <StatusPill tone="idle" label="Not reported" />
    </div>
  );
}

/** A quota window: bar, percentage and reset time. Near the cap and at it stay in neutral ink (usage-claude-windows-near). */
function WindowRow({ name, used, resets, onCheck }: { name: string; used: number; resets: string | null; onCheck?(): void }) {
  const [, tick] = useState(0);
  const remaining = resets ? Date.parse(resets) - Date.now() : Number.NaN;
  useEffect(() => {
    if (!(remaining > 0)) return;
    const timer = window.setTimeout(() => tick((n) => n + 1), Math.min(60_000, remaining));
    return () => window.clearTimeout(timer);
  }, [remaining]);
  if (remaining <= 0 || !Number.isFinite(used) || used < 0) {
    return (
      <div className="limit-win limit-win-plain" role="group" aria-label={name}>
        <div>
          <b>{name}</b>
          <small>{remaining <= 0 ? "This window ended. Check again for the current limit." : "Usage not reported."}</small>
        </div>
        {onCheck ? <NativeButton size="sm" variant="secondary" onClick={onCheck}>Check again</NativeButton> : null}
      </div>
    );
  }
  const percent = Math.min(100, Math.max(0, Math.round(used)));
  const reset = resetText(resets);
  const state = percent >= 100 ? "Limit reached" : percent >= 90 ? "Near the limit" : null;
  return (
    <div className="limit-win" role="group" aria-label={name}>
      <div>
        <b>{name}</b>
        {reset ? <small>{reset.sub}</small> : null}
      </div>
      <div className="limit-used">
        <span
          className="limit-bar"
          role="meter"
          aria-label={name}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
          aria-valuetext={`${percent}% used`}
        >
          <i style={{ width: `${percent}%` }} />
        </span>
        <span className="limit-pct">{percent}% used</span>
      </div>
      <span className="limit-end">
        {reset ? <span className="limit-at">{reset.at}</span> : null}
        {state ? <StatusPill tone="idle" label={state} /> : null}
      </span>
    </div>
  );
}

function ProviderRow({ id, name, note, tone, children }: { id: string; name: string; note: string; tone?: "failed"; children: ReactNode }) {
  return (
    <div className="limit-prow">
      <ProviderLogo engine={{ id, name }} size={16} decorative />
      <span>
        <b>{name}</b>
        <small data-tone={tone}>{note}</small>
      </span>
      <span className="limit-pend">{children}</span>
    </div>
  );
}

interface LimitsViewProps {
  data: LimitsOverview;
  nameOf(engine: string): string;
  /** The installed engines, so an engine with no answer still gets its row. */
  engines?: readonly EngineStatus[] | null;
  /** Reads the engine statuses and the limits again. */
  onCheck?(): void;
  /** Asks one engine again. */
  onRetry?(engine: string): void;
}

interface CodexWindowBucket {
  id: string;
  title: string;
  windows: Array<{ window: LimitWindow; rowName: string }>;
}

/** Splits non-prefixed Codex windows from `{limit_id}:{slot}` bucket windows. */
function groupCodexWindows(windows: readonly LimitWindow[]): {
  main: LimitWindow[];
  buckets: CodexWindowBucket[];
} {
  const main: LimitWindow[] = [];
  const buckets = new Map<string, CodexWindowBucket>();
  for (const entry of windows) {
    const colonAt = entry.id.indexOf(":");
    if (colonAt === -1) {
      main.push(entry);
      continue;
    }
    const limitId = entry.id.slice(0, colonAt);
    const sep = " · ";
    const sepAt = entry.label.indexOf(sep);
    const parsedPrefix = sepAt === -1 ? "" : entry.label.slice(0, sepAt).trim();
    const bucketTitle = parsedPrefix || limitId;
    const suffixLabel = sepAt === -1 ? entry.label : entry.label.slice(sepAt + sep.length);
    const rowName = windowName(suffixLabel, entry.window_minutes);
    const existing = buckets.get(limitId);
    if (existing) {
      existing.windows.push({ window: entry, rowName });
    } else {
      buckets.set(limitId, {
        id: limitId,
        title: bucketTitle,
        windows: [{ window: entry, rowName }],
      });
    }
  }
  return { main, buckets: [...buckets.values()] };
}

/** The Limits tab: a group per engine that reports one, and a row for each provider that does not (usage-claude-windows*, usage-providers*). */
export function LimitsView({ data, nameOf, engines, onCheck, onRetry }: LimitsViewProps) {
  const known = new Map((engines ?? []).map((engine) => [engine.id, engine]));
  const reported = new Map<string, EngineLimits>(data.engines.map((entry) => [entry.engine, entry]));
  const failed = new Set(data.unavailable.map((entry) => entry.engine));
  const present = (id: string) => known.get(id)?.installed === true || reported.has(id) || failed.has(id);
  const isCodexId = (id: string) => id === WINDOW_ENGINE || known.get(id)?.instance_of === WINDOW_ENGINE;

  const claude = present("claude");
  const claudeInstances = [
    ...new Set([
      ...(engines ?? []).filter((engine) => engine.installed && engine.instance_of === "claude").map((engine) => engine.id),
      ...data.engines.map((entry) => entry.engine).filter((id) => known.get(id)?.instance_of === "claude"),
      ...data.unavailable.map((entry) => entry.engine).filter((id) => known.get(id)?.instance_of === "claude"),
    ]),
  ].filter((id) => id !== "claude");
  const claudeIds = [...(claude ? ["claude"] : []), ...claudeInstances];
  const claudeIdSet = new Set(claudeIds);
  const allIds = [
    ...new Set([
      ...(engines ?? []).filter((engine) => engine.installed).map((engine) => engine.id),
      ...data.engines.map((entry) => entry.engine),
      ...data.unavailable.map((entry) => entry.engine),
    ]),
  ];
  const codexIds = allIds.filter(isCodexId);
  const isSignedOut = (id: string) => known.get(id)?.auth === "logged_out";
  // A status sign-out can arrive after the last fresh limits response.
  const isFailed = (id: string) => !isSignedOut(id) && failed.has(id);
  const activeCodexIds = codexIds.filter((id) => !isFailed(id));
  const failedCodexIds = codexIds.filter(isFailed);
  const hasReadableCodex = codexIds.some((id) => !isSignedOut(id) && !isFailed(id));
  const cursorLimits = reported.get("cursor");
  const cursorHasReport =
    cursorLimits !== undefined &&
    (cursorLimits.windows.length > 0 || formatBilledCents(cursorLimits.billed_cents) !== null);
  const cursorFailed = !cursorHasReport && failed.has("cursor");
  // The short line only where Codex has no window to show (signed out or unreadable); the full line everywhere else.
  const claudeNote = (id: string) =>
    codexIds.length > 0 && !hasReadableCodex
      ? `${nameOf(id)} doesn\u2019t report one.`
      : `${nameOf(id)} doesn\u2019t report one. Usage is on the Usage tab.`;
  const windowEngines = data.engines.filter(
    (entry) => !isCodexId(entry.engine) && !claudeIdSet.has(entry.engine) && entry.engine !== "cursor" && entry.windows.length > 0,
  );
  const windowEngineIds = new Set(windowEngines.map((entry) => entry.engine));
  const others = allIds.filter(
    (id) => !claudeIdSet.has(id) && !isCodexId(id) && !(id === "cursor" && (cursorHasReport || cursorFailed)) && !windowEngineIds.has(id),
  );
  const listed = others.length > 0 || failedCodexIds.length > 0 || cursorFailed;
  const empty = claudeIds.length === 0 && codexIds.length === 0 && !cursorHasReport && windowEngines.length === 0 && !listed;
  const plan = (id: string) => reported.get(id)?.plan;
  const title = (id: string) => (plan(id) ? `${nameOf(id)} · ${plan(id)}` : nameOf(id));
  const cursorBilled = formatBilledCents(cursorLimits?.billed_cents);

  return (
    <div className="usage-body limits" data-limits>
      {empty ? <p className="usage-note">No engine reports limits.</p> : null}
      {claudeIds.map((id) => {
        const windows = reported.get(id)?.windows ?? [];
        return (
          <section key={id} className="limit-group" aria-label={title(id)}>
            <h2>{title(id)}</h2>
            {windows.length > 0 ? (
              windows.map((entry) => (
                <WindowRow onCheck={onCheck} key={entry.id} name={windowName(entry.label, entry.window_minutes)} used={entry.used_percent} resets={entry.resets_at} />
              ))
            ) : (
              <NotReportedRow label="Subscription window" note={claudeNote(id)} />
            )}
            <ClaudeResetCredits engineId={id} onRedeemed={onCheck} />
          </section>
        );
      })}
      {activeCodexIds.map((id) => {
        const signedOut = isSignedOut(id);
        const windows = reported.get(id)?.windows ?? [];
        const grouped = groupCodexWindows(windows);
        return (
          <section className="limit-group" key={id} aria-label={title(id)}>
            <h2>{title(id)}</h2>
            {signedOut ? (
              <div className="limit-win limit-win-plain">
                <div>
                  <b>Weekly limit</b>
                  <small>{nameOf(id)} is signed out. Sign in with the CLI, then check again.</small>
                </div>
                <span className="limit-end">
                  <a className="native-btn native-btn-secondary native-btn-sm usage-link-btn" href={routeHref({ name: "settings", section: "providers" })}>
                    Open Providers
                  </a>
                  {onCheck ? (
                    <NativeButton size="sm" variant="secondary" onClick={onCheck}>
                      Check again
                    </NativeButton>
                  ) : null}
                </span>
              </div>
            ) : windows.length > 0 ? (
              <>
                {grouped.main.map((entry) => (
                  <WindowRow
                    onCheck={onCheck}
                    key={entry.id}
                    name={windowName(entry.label, entry.window_minutes, entry.id)}
                    used={entry.used_percent}
                    resets={entry.resets_at}
                  />
                ))}
                {grouped.buckets.map((bucket) => (
                  <div className="limit-bucket" key={bucket.id}>
                    <h3
                      style={{
                        margin: 0,
                        padding: "12px 0 4px",
                        color: "var(--color-textSoft)",
                        fontSize: "var(--text-meta)",
                        fontWeight: 500,
                      }}
                    >
                      {bucket.title}
                    </h3>
                    {bucket.windows.map(({ window: entry, rowName }) => (
                      <WindowRow
                        onCheck={onCheck}
                        key={entry.id}
                        name={rowName}
                        used={entry.used_percent}
                        resets={entry.resets_at}
                      />
                    ))}
                  </div>
                ))}
              </>
            ) : (
              <NotReportedRow label="Subscription window" />
            )}
          </section>
        );
      })}
      {cursorHasReport && cursorLimits ? (
        <section className="limit-group" aria-label={title("cursor")}>
          <div className="limit-group-head">
            <h2>{title("cursor")}</h2>
            {cursorBilled ? <StatusPill tone="idle" label={cursorBilled} /> : null}
          </div>
          {cursorLimits.windows.length > 0 ? (
            cursorLimits.windows.map((entry) => (
              <WindowRow
                onCheck={onCheck}
                key={entry.id}
                name={windowName(entry.label, entry.window_minutes, entry.id, "cursor")}
                used={entry.used_percent}
                resets={entry.resets_at}
              />
            ))
          ) : (
            <NotReportedRow label="Subscription window" />
          )}
        </section>
      ) : null}
      {windowEngines.map((entry) => (
        <section key={entry.engine} className="limit-group" aria-label={title(entry.engine)}>
          <h2>{title(entry.engine)}</h2>
          {entry.windows.map((window) => (
            <WindowRow
              onCheck={onCheck}
              key={window.id}
              name={windowName(window.label, window.window_minutes, window.id, entry.engine)}
              used={window.used_percent}
              resets={window.resets_at}
            />
          ))}
        </section>
      ))}
      {listed ? (
        <section className="limit-group" aria-label="Reported by each engine">
          <h2>Reported by each engine</h2>
          <p className="limit-intro">
            Orbyn reads a limit through the engine{"’"}s own CLI or a supported session protocol, not from token files or a provider{"’"}s quota
            endpoint, so a provider with no such route says so.
          </p>
          {failedCodexIds.map((id) => (
            <ProviderRow key={id} id={id} name={nameOf(id)} tone="failed" note={"Couldn\u2019t read the limit."}>
              {onRetry ? (
                <NativeButton size="sm" variant="secondary" onClick={() => onRetry(id)}>
                  Try again
                </NativeButton>
              ) : null}
            </ProviderRow>
          ))}
          {cursorFailed ? (
            <ProviderRow id="cursor" name={nameOf("cursor")} tone="failed" note={"Couldn\u2019t read the limit."}>
              {onRetry ? (
                <NativeButton size="sm" variant="secondary" onClick={() => onRetry("cursor")}>
                  Try again
                </NativeButton>
              ) : null}
            </ProviderRow>
          ) : null}
          {others.map((id) => (
            <ProviderRow key={id} id={id} name={nameOf(id)} note="No supported route yet">
              <StatusPill tone="idle" label="Not reported" />
            </ProviderRow>
          ))}
        </section>
      ) : null}
    </div>
  );
}

/** Limits while an engine is asked (usage-claude-windows-loading): the rows that need no answer stay, and Codex shows a quiet placeholder. */
export function LimitsAsking({ nameOf, engines }: { nameOf(engine: string): string; engines: readonly EngineStatus[] }) {
  const installed = (id: string) => engines.some((engine) => engine.id === id && engine.installed);
  const codexEngines = engines.filter(
    (engine) => engine.installed && (engine.id === WINDOW_ENGINE || engine.instance_of === WINDOW_ENGINE),
  );
  return (
    <div className="usage-body limits" data-limits role="status">
      {installed("claude") ? (
        <section className="limit-group" aria-label={nameOf("claude")}>
          <h2>{nameOf("claude")}</h2>
          <NotReportedRow label="Subscription window" note={`${nameOf("claude")} doesn’t report one. Usage is on the Usage tab.`} />
        </section>
      ) : null}
      {codexEngines.map((entry) => (
        <section className="limit-group" key={entry.id} aria-label={nameOf(entry.id)}>
          <h2>{nameOf(entry.id)}</h2>
          <p className="limit-intro">Asking {nameOf(entry.id)}{"…"}</p>
          <div className="limit-win" aria-hidden>
            <div>
              <b>Weekly limit</b>
            </div>
            <div className="limit-used">
              <span className="limit-bar">
                <i style={{ width: 0 }} />
              </span>
            </div>
            <span className="limit-end">
              <Loader2 size={11} strokeWidth={1.5} className="spin" aria-label="Loading" />
            </span>
          </div>
        </section>
      ))}
    </div>
  );
}
