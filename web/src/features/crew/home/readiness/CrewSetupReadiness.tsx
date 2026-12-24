import type { JSX } from "react";
import { NativeButton } from "../../../../ui/native";
import {
  readinessActionHint,
  readinessSentence,
  readinessStepLabel,
  recheckFailedLine,
  sessionUnverified,
  useEngineReadiness,
} from "../../../../product/engines/readiness";
import { toWireProvider } from "../crewProfileCodec";
import "../../../enginehost";
import "./readiness.css";

/** One provider's readiness for the bots that run on it: installed, reachable, signed in, models, session. */
function ProviderReadiness({ provider }: { provider: string }): JSX.Element | null {
  const engine = toWireProvider(provider);
  const { readiness, loading, error, refresh } = useEngineReadiness(engine);
  if (!readiness || readiness.first_failing_step == null) return null;
  const step = readiness.first_failing_step;
  const unverified = sessionUnverified(readiness);
  const title = unverified
    ? `${provider} · session start unverified`
    : `${provider} · not ready (${readinessStepLabel(step)})`;
  const hint = unverified ? null : readinessActionHint(readiness);
  const sentence = readinessSentence(readiness);
  const failedLine = error ? recheckFailedLine(readiness) : null;
  return (
    <div className="eh-gap crew-setup-readiness" role="status" data-engine={readiness.engine} data-step={step} aria-busy={loading || undefined}>
      <span className="eh-gap-text">
        <b>{title}</b>
        <small>{hint && !sentence.includes(hint) ? `${sentence} ${hint}` : sentence}</small>
        {failedLine ? <small className="readiness-error">{failedLine}</small> : null}
      </span>
      <span className="eh-gap-end">
        {loading ? <span className="readiness-spin spin" aria-hidden="true" /> : null}
        {loading ? <span className="sr-only">Rechecking…</span> : null}
        <NativeButton size="sm" busy={loading} onClick={refresh}>Recheck</NativeButton>
      </span>
    </div>
  );
}

/**
 * The shared readiness record for every provider the enabled Crew bots will run on. A provider that is
 * installed but cannot run a bot says which stage failed and how to fix it, where the roles are set up,
 * instead of failing later when a task starts. Frames: crew-setup-readiness,
 * crew-setup-readiness-recheck, crew-setup-readiness-narrow (designs 92818f75).
 */
export function CrewSetupReadiness({ providers }: { providers: readonly string[] }): JSX.Element | null {
  const unique = [...new Set(providers.map((provider) => provider.trim()).filter(Boolean))];
  if (unique.length === 0) return null;
  return (
    <section className="crew-setup-readiness-list" aria-label="Provider readiness">
      {unique.map((provider) => <ProviderReadiness key={provider} provider={provider} />)}
    </section>
  );
}
