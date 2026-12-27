import { useEffect, useMemo, useRef, type JSX } from "react";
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

function providerNeedsSignIn(readiness: { first_failing_step?: string | null; actions?: readonly string[] }): boolean {
  return (
    readiness.first_failing_step === "authenticated" ||
    (readiness.actions ?? []).includes("sign_in")
  );
}

/**
 * The shared readiness record for every provider the enabled Crew bots will run on.
 * Consolidates multiple unready providers into one compact summary banner with a Recheck all
 * action plus per-provider Recheck / Sign in controls.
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

  const anyLoading = unready.some((entry) => entry.loading);
  const bannerRef = useRef<HTMLDivElement>(null);
  const pendingFocusRestore = useRef(false);
  const unreadyKey = unready.map((entry) => entry.engine).join(",");
  const prevCount = useRef(unready.length);

  useEffect(() => {
    const shrunk = unready.length > 0 && unready.length < prevCount.current;
    prevCount.current = unready.length;
    if (!pendingFocusRestore.current) return;
    if (!shrunk) {
      if (!anyLoading) pendingFocusRestore.current = false;
      return;
    }
    pendingFocusRestore.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      bannerRef.current?.focus({ preventScroll: true });
    }
  }, [unready.length, unreadyKey, anyLoading]);

  if (unready.length === 0) return null;

  const handleRecheckAll = () => {
    pendingFocusRestore.current = true;
    for (const entry of unready) {
      void refreshEngineReadiness(entry.engine);
    }
  };
  const handleRecheckOne = (engine: string) => {
    pendingFocusRestore.current = true;
    void refreshEngineReadiness(engine);
  };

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
    const needsSignIn = providerNeedsSignIn(single.readiness);
    return (
      <section className="crew-setup-readiness-list" aria-label="Provider readiness">
        <div
          ref={bannerRef}
          tabIndex={-1}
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
              <a
                className="crew-setup-readiness-link"
                href={routeHref({ name: "settings", section: "providers", provider: single.engine })}
              >
                Sign in
              </a>
            ) : null}
            {single.loading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
            {single.loading ? <span className="sr-only">Rechecking…</span> : null}
            <NativeButton size="sm" busy={single.loading} onClick={() => handleRecheckOne(single.engine)}>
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
        ref={bannerRef}
        tabIndex={-1}
        className="eh-gap crew-setup-readiness crew-setup-readiness-multi"
        role="status"
        data-engines={unready.map((entry) => entry.readiness.engine).join(",")}
        aria-busy={anyLoading || undefined}
      >
        <div className="crew-setup-readiness-head">
          <b>{unready.length} providers not ready</b>
          <span className="eh-gap-end">
            {anyLoading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
            {anyLoading ? <span className="sr-only">Rechecking…</span> : null}
            <NativeButton size="sm" busy={anyLoading} onClick={handleRecheckAll}>
              Recheck all
            </NativeButton>
          </span>
        </div>
        <div className="crew-setup-readiness-rows">
          {unready.map((entry) => {
            const step = entry.readiness.first_failing_step!;
            const unverified = sessionUnverified(entry.readiness);
            const reason = unverified ? "session start unverified" : readinessStepLabel(step);
            const sentence = readinessSentence(entry.readiness);
            const failedLine = entry.error ? recheckFailedLine(entry.readiness) : null;
            const entryNeedsSignIn = providerNeedsSignIn(entry.readiness);
            return (
              <div
                key={entry.engine}
                className="crew-setup-readiness-row"
                data-engine={entry.readiness.engine}
                data-step={step}
                aria-busy={entry.loading || undefined}
              >
                <small className="crew-setup-readiness-row-text">
                  <strong>{entry.provider}</strong> ({reason}): {sentence}
                  {failedLine ? <span className="readiness-error"> {failedLine}</span> : null}
                </small>
                <span className="crew-setup-readiness-row-actions">
                  {entryNeedsSignIn ? (
                    <a
                      className="crew-setup-readiness-link"
                      href={routeHref({ name: "settings", section: "providers", provider: entry.engine })}
                      aria-label={`Sign in to ${entry.provider}`}
                    >
                      Sign in
                    </a>
                  ) : null}
                  {entry.loading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
                  {entry.loading ? <span className="sr-only">Rechecking {entry.provider}…</span> : null}
                  <NativeButton
                    size="sm"
                    busy={entry.loading}
                    aria-label={`Recheck ${entry.provider}`}
                    onClick={() => handleRecheckOne(entry.engine)}
                  >
                    Recheck
                  </NativeButton>
                </span>
              </div>
            );
          })}
        </div>
      </div>
    </section>
  );
}
