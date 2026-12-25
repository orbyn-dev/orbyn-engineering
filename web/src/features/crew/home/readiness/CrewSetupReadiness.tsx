import { useMemo, type JSX } from "react";
import { routeHref } from "../../../../product/state/route";
import { NativeButton } from "../../../../ui/native";
import {
  readinessActionHint,
  readinessSentence,
  readinessStepLabel,
  recheckFailedLine,
  refreshEngineReadiness,
  sessionUnverified,
  useEnginesReadinessStates,
} from "../../../../product/engines/readiness";
import { toWireProvider } from "../crewProfileCodec";
import "../../../enginehost";
import "./readiness.css";

function formatProviderLabel(provider: string, engine: string): string {
  if (engine === "claude" || /^claude\s*sdk$/i.test(provider.trim())) return "Claude Code";
  return provider.trim();
}

/**
 * The shared readiness record for every provider the enabled Crew bots will run on.
 * Consolidates multiple unready providers into one compact summary banner with a single
 * Recheck button (and a direct Sign in link to Settings › Providers when signed out).
 */
export function CrewSetupReadiness({ providers }: { providers: readonly string[] }): JSX.Element | null {
  const uniqueProviders = useMemo(() => {
    const byEngine = new Map<string, string>();
    for (const raw of providers) {
      const trimmed = raw.trim();
      if (!trimmed) continue;
      const engine = toWireProvider(trimmed);
      if (!byEngine.has(engine)) {
        byEngine.set(engine, formatProviderLabel(trimmed, engine));
      }
    }
    return [...byEngine.entries()];
  }, [providers]);
  const engineIds = useMemo(
    () => uniqueProviders.map(([engine]) => engine),
    [uniqueProviders],
  );
  const states = useEnginesReadinessStates(engineIds);

  const unready = uniqueProviders
    .map(([engine, provider]) => {
      const state = states[engine];
      if (!state?.readiness || state.readiness.first_failing_step == null) return null;
      return {
        provider,
        engine,
        readiness: state.readiness,
        loading: state.loading,
        error: state.error,
      };
    })
    .filter((entry): entry is NonNullable<typeof entry> => entry !== null);

  if (unready.length === 0) return null;

  const anyLoading = unready.some((entry) => entry.loading);
  const needsSignIn = unready.some(
    (entry) =>
      entry.readiness.first_failing_step === "authenticated" ||
      (entry.readiness.actions ?? []).includes("sign_in"),
  );
  const handleRecheckAll = () => {
    for (const entry of unready) {
      void refreshEngineReadiness(entry.engine);
    }
  };
  const providersHref = routeHref({ name: "settings", section: "providers" });

  if (unready.length === 1) {
    const single = unready[0]!;
    const step = single.readiness.first_failing_step!;
    const unverified = sessionUnverified(single.readiness);
    const title = unverified
      ? `${single.provider} · session start unverified`
      : `${single.provider} · not ready (${readinessStepLabel(step)})`;
    const hint = unverified ? null : readinessActionHint(single.readiness);
    const sentence = readinessSentence(single.readiness);
    const failedLine = single.error ? recheckFailedLine(single.readiness) : null;
    return (
      <section className="crew-setup-readiness-list" aria-label="Provider readiness">
        <div
          className="eh-gap crew-setup-readiness"
          role="status"
          data-engine={single.readiness.engine}
          data-step={step}
          aria-busy={single.loading || undefined}
        >
          <span className="eh-gap-text">
            <b>{title}</b>
            <small>{hint && !sentence.includes(hint) ? `${sentence} ${hint}` : sentence}</small>
            {failedLine ? <small className="readiness-error">{failedLine}</small> : null}
          </span>
          <span className="eh-gap-end">
            {needsSignIn ? (
              <a className="crew-setup-readiness-link" href={providersHref}>
                Sign in
              </a>
            ) : null}
            {single.loading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
            {single.loading ? <span className="sr-only">Rechecking…</span> : null}
            <NativeButton size="sm" busy={single.loading} onClick={handleRecheckAll}>
              Recheck
            </NativeButton>
          </span>
        </div>
      </section>
    );
  }

  return (
    <section className="crew-setup-readiness-list" aria-label="Provider readiness">
      <div
        className="eh-gap crew-setup-readiness"
        role="status"
        data-engines={unready.map((entry) => entry.readiness.engine).join(",")}
        aria-busy={anyLoading || undefined}
      >
        <span className="eh-gap-text">
          <b>{unready.length} providers not ready</b>
          {unready.map((entry) => {
            const step = entry.readiness.first_failing_step!;
            const unverified = sessionUnverified(entry.readiness);
            const reason = unverified ? "session start unverified" : readinessStepLabel(step);
            const sentence = readinessSentence(entry.readiness);
            const failedLine = entry.error ? recheckFailedLine(entry.readiness) : null;
            return (
              <small key={entry.engine}>
                <strong>{entry.provider}</strong> ({reason}): {sentence}
                {failedLine ? <span className="readiness-error"> {failedLine}</span> : null}
              </small>
            );
          })}
        </span>
        <span className="eh-gap-end">
          {needsSignIn ? (
            <a className="crew-setup-readiness-link" href={providersHref}>
              Sign in
            </a>
          ) : null}
          {anyLoading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
          {anyLoading ? <span className="sr-only">Rechecking…</span> : null}
          <NativeButton size="sm" busy={anyLoading} onClick={handleRecheckAll}>
            Recheck
          </NativeButton>
        </span>
      </div>
    </section>
  );
}
