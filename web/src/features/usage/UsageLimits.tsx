import { Loader2 } from "lucide-react";
import { Fragment, useEffect, useState, type ReactNode } from "react";
import type { EngineLimits, EngineStatus, LimitsOverview } from "../../api/types";
type LimitWindow = EngineLimits["windows"][number];
import { NativeButton, StatusPill } from "../../ui/native";
import { ProviderLogo } from "../../product/ui/ProviderLogo";
import { routeHref } from "../../product/state/route";
import { formatBilledCents } from "./usageModel";
import { UsageDisclosure } from "./UsageParts";
import "./support/usageLimitsHead.css";
import "./support/usageLimitsPace.css";
import { ClaudeResetCredits } from "./support/ClaudeResetCredits";
import { PaceBar } from "./limits/PaceBar";
import { PooledLimitsSection } from "./limits/PooledLimitsSection";
import { collectLimitPools, METERED_FAMILIES, resetText, windowName } from "./limits/usageLimitsModel";

export { resetText };

/** How long Limits may load before the page stops waiting for the engine. */
export const LIMITS_WAIT_MS = 8000;

const WINDOW_ENGINE = "codex";
const ASKING_METERED_FAMILIES = new Set<string>(METERED_FAMILIES.filter((family) => family !== "claude"));

/** Whether an installed engine should display an Asking placeholder while Limits overview loads. */
export function isAskingMeteredEngine(engine: EngineStatus): boolean {
  return engine.installed && ASKING_METERED_FAMILIES.has(engine.instance_of ?? engine.id);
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

/** A quota window: bar with pace tick, percentage and reset time. Below 90% stays neutral ink; >= 90% shifts to amber and >= 100% shifts to red. */
function WindowRow({
  name,
  used,
  windowMinutes,
  resets,
  onCheck,
}: {
  name: string;
  used: number;
  windowMinutes: number | bigint | null;
  resets: string | null;
  onCheck?(): void;
}) {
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
  const exactUsed = Math.min(100, Math.max(0, used));
  const percent = Math.round(exactUsed);
  const reset = resetText(resets);
  const state = percent >= 100 ? "Limit reached" : percent >= 90 ? "Near the limit" : null;
  const limitTone = percent >= 100 ? "danger" : percent >= 90 ? "warn" : undefined;
  return (
    <div className="limit-win" data-limit-tone={limitTone} role="group" aria-label={name}>
      <div>
        <b>{name}</b>
        {reset ? <small>{reset.sub}</small> : null}
      </div>
      <PaceBar name={name} percent={percent} usedPercent={exactUsed} windowMinutes={windowMinutes} resetsAt={resets} />
      <span className="limit-end">
        {reset ? <span className="limit-at">{reset.at}</span> : null}
        {state ? <StatusPill tone={percent >= 100 ? "failed" : "waiting"} label={state} /> : null}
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

function SectionHead({
  heading,
  entry,
  sharedWith,
}: {
  heading: string;
  entry?: EngineLimits;
  sharedWith?: readonly string[];
}) {
  const billed = formatBilledCents(entry?.billed_cents);
  const lastKnown = entry?.retained_last_good === true;
  return (
    <>
      {billed || lastKnown ? (
        <div className="limit-group-head">
          <h2>{heading}</h2>
          <span className="limit-group-pills" title="Provider limits report (current billing period); separate from the Account statement reading">
            {lastKnown ? <StatusPill tone="idle" label="Last known" /> : null}
            {billed ? <StatusPill tone="idle" label={billed} /> : null}
          </span>
        </div>
      ) : (
        <h2>{heading}</h2>
      )}
      {sharedWith && sharedWith.length > 0 ? (
        <p className="limit-shared-note">Shares credentials with {sharedWith.join(", ")}</p>
      ) : null}
    </>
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
  const familyOf = (id: string) => known.get(id)?.instance_of ?? id;
  const isCodexId = (id: string) => familyOf(id) === WINDOW_ENGINE;
  const isClaudeId = (id: string) => familyOf(id) === "claude";
  const isCursorId = (id: string) => familyOf(id) === "cursor";

  const allIds = [
    ...new Set([
      ...(engines ?? []).filter((engine) => engine.installed).map((engine) => engine.id),
      ...data.engines.map((entry) => entry.engine),
      ...data.unavailable.map((entry) => entry.engine),
    ]),
  ];

  const isSignedOut = (id: string) => known.get(id)?.auth === "logged_out";
  // A status sign-out can arrive after the last fresh limits response.
  const isFailed = (id: string) => !isSignedOut(id) && failed.has(id);

  const hasReport = (id: string) => {
    const entry = reported.get(id);
    return entry !== undefined && (entry.windows.length > 0 || formatBilledCents(entry.billed_cents) !== null);
  };

  const claudeIds = allIds.filter(isClaudeId);
  const activeClaudeIds = claudeIds.filter(hasReport);
  const failedClaudeIds = claudeIds.filter((id) => !hasReport(id) && isFailed(id));

  const codexIds = allIds.filter(isCodexId);
  const activeCodexIds = codexIds.filter((id) => isSignedOut(id) || hasReport(id));
  const failedCodexIds = codexIds.filter((id) => !isSignedOut(id) && !hasReport(id) && isFailed(id));
  const hasReadableCodex = codexIds.some((id) => !isSignedOut(id) && !isFailed(id));

  const cursorIds = allIds.filter(isCursorId);
  const activeCursorIds = cursorIds.filter(hasReport);
  const failedCursorIds = cursorIds.filter((id) => !hasReport(id) && isFailed(id));

  const claudeNote = (id: string) =>
    codexIds.length > 0 && !hasReadableCodex
      ? `${nameOf(id)} doesn\u2019t report one.`
      : `${nameOf(id)} doesn\u2019t report a limit. See Tokens for usage.`;

  const windowEngines = data.engines.filter(
    (entry) =>
      !isCodexId(entry.engine) &&
      !isClaudeId(entry.engine) &&
      !isCursorId(entry.engine) &&
      hasReport(entry.engine),
  );
  const activeSet = new Set([
    ...activeClaudeIds,
    ...activeCodexIds,
    ...activeCursorIds,
    ...windowEngines.map((entry) => entry.engine),
  ]);
  const failedOtherIds = allIds.filter(
    (id) => !isClaudeId(id) && !isCodexId(id) && !isCursorId(id) && !activeSet.has(id) && isFailed(id),
  );
  const failedAllIds = [...failedClaudeIds, ...failedCodexIds, ...failedCursorIds, ...failedOtherIds];
  const failedAllSet = new Set(failedAllIds);

  const unreportedIds = allIds.filter((id) => !activeSet.has(id) && !failedAllSet.has(id));

  const empty = activeSet.size === 0 && failedAllIds.length === 0 && unreportedIds.length === 0;

  const plan = (id: string) => reported.get(id)?.plan;
  const title = (id: string) => (plan(id) ? `${nameOf(id)} · ${plan(id)}` : nameOf(id));

  const { pools, sharedWithByEngine } = collectLimitPools({
    engineLimits: data.engines,
    engines,
    nameOf,
  });
  const poolByFamily = new Map(pools.map((pool) => [pool.family, pool]));
  const renderedPools = new Set<string>();
  const renderPoolOnce = (family: string) => {
    if (renderedPools.has(family)) return null;
    const pool = poolByFamily.get(family);
    if (!pool) return null;
    renderedPools.add(family);
    return <PooledLimitsSection key={`pool:${family}`} pool={pool} />;
  };

  return (
    <div className="usage-body limits" data-limits>
      {empty ? <p className="usage-note">No engine reports limits.</p> : null}
      {activeClaudeIds.length > 0 ? renderPoolOnce("claude") : null}
      {activeClaudeIds.map((id) => {
        const entry = reported.get(id);
        const windows = entry?.windows ?? [];
        return (
          <section key={id} className="limit-group" aria-label={title(id)}>
            <SectionHead heading={title(id)} entry={entry} sharedWith={sharedWithByEngine[id]} />
            {windows.length > 0 ? (
              windows.map((win) => (
                <WindowRow
                  onCheck={onCheck}
                  key={win.id}
                  name={windowName(win.label, win.window_minutes, win.id)}
                  used={win.used_percent}
                  windowMinutes={win.window_minutes}
                  resets={win.resets_at}
                />
              ))
            ) : (
              <NotReportedRow label="Subscription window" note={claudeNote(id)} />
            )}
            <ClaudeResetCredits engineId={id} onRedeemed={onCheck} />
          </section>
        );
      })}
      {unreportedIds.filter(isClaudeId).map((id) => (
        <ClaudeResetCredits key={`reset-${id}`} engineId={id} onRedeemed={onCheck} />
      ))}
      {activeCodexIds.length > 0 ? renderPoolOnce(WINDOW_ENGINE) : null}
      {activeCodexIds.map((id) => {
        const signedOut = isSignedOut(id);
        const entry = reported.get(id);
        const windows = entry?.windows ?? [];
        const grouped = groupCodexWindows(windows);
        return (
          <section className="limit-group" key={id} aria-label={title(id)}>
            <SectionHead heading={title(id)} entry={entry} sharedWith={sharedWithByEngine[id]} />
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
                {grouped.main.map((win) => (
                  <WindowRow
                    onCheck={onCheck}
                    key={win.id}
                    name={windowName(win.label, win.window_minutes, win.id)}
                    used={win.used_percent}
                    windowMinutes={win.window_minutes}
                    resets={win.resets_at}
                  />
                ))}
                {grouped.buckets.map((bucket) => (
                  <div className="limit-bucket" key={bucket.id}>
                    <h3>{bucket.title}</h3>
                    {bucket.windows.map(({ window: win, rowName }) => (
                      <WindowRow
                        onCheck={onCheck}
                        key={win.id}
                        name={rowName}
                        used={win.used_percent}
                        windowMinutes={win.window_minutes}
                        resets={win.resets_at}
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
      {activeCursorIds.length > 0 ? renderPoolOnce("cursor") : null}
      {activeCursorIds.map((id) => {
        const entry = reported.get(id)!;
        return (
          <section key={id} className="limit-group" aria-label={title(id)}>
            <SectionHead heading={title(id)} entry={entry} sharedWith={sharedWithByEngine[id]} />
            {entry.windows.length > 0 ? (
              entry.windows.map((win) => (
                <WindowRow
                  onCheck={onCheck}
                  key={win.id}
                  name={windowName(win.label, win.window_minutes, win.id, id, "cursor")}
                  used={win.used_percent}
                  windowMinutes={win.window_minutes}
                  resets={win.resets_at}
                />
              ))
            ) : (
              <NotReportedRow label="Subscription window" />
            )}
          </section>
        );
      })}
      {windowEngines.map((entry) => {
        const family = familyOf(entry.engine);
        return (
          <Fragment key={entry.engine}>
            {renderPoolOnce(family)}
            <section className="limit-group" aria-label={title(entry.engine)}>
              <SectionHead heading={title(entry.engine)} entry={entry} sharedWith={sharedWithByEngine[entry.engine]} />
              {entry.windows.length > 0 ? (
                entry.windows.map((win) => (
                  <WindowRow
                    onCheck={onCheck}
                    key={win.id}
                    name={windowName(win.label, win.window_minutes, win.id, entry.engine, family)}
                    used={win.used_percent}
                    windowMinutes={win.window_minutes}
                    resets={win.resets_at}
                  />
                ))
              ) : (
                <NotReportedRow label="Subscription window" />
              )}
            </section>
          </Fragment>
        );
      })}
      {failedAllIds.length > 0 ? (
        <section className="limit-group" aria-label="Reported by each engine">
          <h2>Reported by each engine</h2>
          {failedAllIds.map((id) => (
            <ProviderRow key={id} id={id} name={nameOf(id)} tone="failed" note={"Couldn\u2019t read the limit."}>
              {onRetry ? (
                <NativeButton size="sm" variant="secondary" aria-label={`Try again for ${nameOf(id)}`} onClick={() => onRetry(id)}>
                  Try again
                </NativeButton>
              ) : null}
            </ProviderRow>
          ))}
        </section>
      ) : null}
      {unreportedIds.length > 0 ? (
        <UsageDisclosure summary="Other providers" meta={`${unreportedIds.length} not reported`}>
          {unreportedIds.map((id) => (
            <ProviderRow key={id} id={id} name={nameOf(id)} note={isClaudeId(id) ? claudeNote(id) : "No supported route yet"}>
              <StatusPill tone="idle" label="Not reported" />
            </ProviderRow>
          ))}
        </UsageDisclosure>
      ) : null}
    </div>
  );
}

/** Limits while metered engines are asked (usage-claude-windows-loading): Claude stays, and installed metered engines show quiet placeholders. */
export function LimitsAsking({ nameOf, engines }: { nameOf(engine: string): string; engines: readonly EngineStatus[] }) {
  const claudeEngines = engines.filter(
    (engine) => engine.installed && (engine.instance_of ?? engine.id) === "claude",
  );
  const meteredEngines = engines.filter(isAskingMeteredEngine);
  return (
    <div className="usage-body limits" data-limits role="status">
      {claudeEngines.map((entry) => (
        <section className="limit-group" key={entry.id} aria-label={nameOf(entry.id)}>
          <h2>{nameOf(entry.id)}</h2>
          <NotReportedRow label="Subscription window" note={`${nameOf(entry.id)} doesn’t report a limit. See Tokens for usage.`} />
        </section>
      ))}
      {meteredEngines.map((entry) => (
        <section className="limit-group" key={entry.id} aria-label={nameOf(entry.id)}>
          <h2>{nameOf(entry.id)}</h2>
          <p className="limit-intro">Asking {nameOf(entry.id)}{"…"}</p>
          <div className="limit-win" aria-hidden>
            <div>
              <b>{(entry.instance_of ?? entry.id) === WINDOW_ENGINE ? "Weekly limit" : "Subscription window"}</b>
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