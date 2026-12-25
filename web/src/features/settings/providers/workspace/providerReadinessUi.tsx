/** Readiness, capability and layout atoms shared by every Settings → Providers area (frames providers-index, provider-*, provider-readiness-*). */
import { Check, Minus, X } from "lucide-react";
import type { ReactNode } from "react";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import type { ProviderReadiness } from "../../../../generated/ProviderReadiness";
import type { ReadinessStage } from "../../../../generated/ReadinessStage";
import type { ReadinessStep } from "../../../../generated/ReadinessStep";
import { ProviderLogo } from "../../../../product/ui/ProviderLogo";
import { StatusPill, type StatusPillTone } from "../../../../ui/native";
import {
  STEP_LABELS, familyOf, readinessStagePlan, shortenHome, stageOf, type StatusTone,
} from "./providerWorkspaceData";

export const pillTone = (tone: StatusTone): StatusPillTone =>
  tone === "good" ? "done" : tone === "wait" ? "waiting" : tone === "bad" ? "failed" : "idle";

/** A status pill: the design's good / wait / bad / muted tones through the app's own pill. */
export function TonePill({ tone, label }: { tone: StatusTone; label: string }) {
  return <StatusPill tone={pillTone(tone)} label={label} className="pw-pill" />;
}

export function Mark({ engine }: { engine: Pick<EngineStatus, "id" | "name" | "instance_of"> }) {
  return (
    <span className="pw-mark" aria-hidden="true">
      <ProviderLogo engine={engine} size={16} decorative />
    </span>
  );
}

export function SummaryStrip({ children }: { children: ReactNode }) {
  return <div className="pw-summary">{children}</div>;
}

export function Facts({ items }: { items: readonly (readonly [string, ReactNode])[] }) {
  return (
    <div className="pw-facts">
      {items.map(([label, value]) => (
        <div key={label} className="pw-fact"><small>{label}</small><b>{value}</b></div>
      ))}
    </div>
  );
}

export function Callout({ title, tone, role, children, actions }: {
  title: string;
  tone?: "warn" | "alert" | "ok" | "info";
  role?: "note" | "alert" | "status";
  children: ReactNode;
  actions?: ReactNode;
}) {
  const classes = ["pw-callout", tone ? `pw-callout-${tone}` : ""].filter(Boolean).join(" ");
  return (
    <div className={classes} role={role}>
      <b className="pw-callout-title">{title}</b>
      <div className="pw-callout-body">{children}</div>
      {actions ? <div className="pw-callout-actions">{actions}</div> : null}
    </div>
  );
}

const stageWord: Record<ReadinessStage["status"], string> = {
  ready: "Passed",
  failed: "Failed",
  unknown: "Unknown",
  not_checked: "Not checked",
};

function executableLabel(engine: EngineStatus, record: ProviderReadiness): string {
  if (record.runtime.path) return shortenHome(record.runtime.path);
  return engine.name;
}

/** A ready stage has no detail from the service; write what the record actually proves, never an integrity claim. */
function readyDetail(step: ReadinessStep, engine: EngineStatus, record: ProviderReadiness, models: EngineModels | null): string {
  const version = record.runtime.version ?? engine.version;
  switch (step) {
    case "runtime_installed":
      return `${executableLabel(engine, record)}${version ? ` ${version}` : ""} found.`;
    case "runtime_reachable":
      return "The installed runtime reported no problem.";
    case "authenticated":
      if (familyOf(engine) === "deepseek") return record.account ? `Connected · ${record.account}.` : "Connected.";
      if (record.account) return `Signed in as ${record.account}.`;
      return engine.auth === "not_applicable" ? "Sign-in is not required for this adapter." : "Signed in.";
    case "model_available": {
      const count = models?.models.length ?? 0;
      const fallback = models?.models.find((model) => model.is_default) ?? models?.models[0] ?? null;
      if (count === 0) return "The engine offered a model.";
      return `${count} model${count === 1 ? "" : "s"} offered${fallback ? ` (default ${fallback.label})` : ""}.`;
    }
    case "session_startable":
      return engine.tier === "acp"
        ? "A session started during discovery (ACP model discovery opens and closes one; no prompt was sent)."
        : "A session start was observed.";
  }
}

export function stageDetail(stage: ReadinessStage, engine: EngineStatus, record: ProviderReadiness, models: EngineModels | null): string {
  if (stage.status === "ready") return `Passed · ${readyDetail(stage.step, engine, record, models)}`;
  const detail = stage.detail?.trim();
  if (stage.step === "authenticated" && stage.status === "failed" && familyOf(engine) === "deepseek"
    && (!detail || detail === "The engine is signed out.")) {
    return "Failed · Check your API key in Account & Connection.";
  }
  if (detail) return `${stageWord[stage.status]} · ${detail}`;
  return stage.status === "not_checked" ? "Not checked." : `${stageWord[stage.status]}.`;
}

/** The five ordered readiness steps, first failing step flagged, and the same footer the frames carry. */
export function ReadinessSteps({ engine, record, models }: {
  engine: EngineStatus;
  record: ProviderReadiness;
  models: EngineModels | null;
}) {
  const stages = readinessStagePlan(record);
  const first = record.first_failing_step;
  const failingStage = first ? stageOf(record, first) : null;
  const actualFailure = first && failingStage?.status !== "unknown" ? first : null;
  return (
    <>
      <ol className="pw-steps" aria-label="Readiness steps">
        {stages.map((stage) => {
          const isFirst = actualFailure === stage.step;
          const icon = stage.status === "ready" ? <Check size={13} strokeWidth={2} aria-hidden />
            : stage.status === "failed" ? <X size={13} strokeWidth={2} aria-hidden />
              : <Minus size={13} strokeWidth={2} aria-hidden />;
          return (
            <li key={stage.step} className={`pw-step pw-step-${stage.status}`}>
              <span className={`pw-step-ico pw-step-ico-${stage.status}`} aria-hidden="true">{icon}</span>
              <div className="pw-step-body">
                <b>{STEP_LABELS[stage.step]}</b>
                <small>{stageDetail(stage, engine, record, models)}</small>
              </div>
              {isFirst ? <span className="pw-step-flag">First failing step</span> : null}
            </li>
          );
        })}
      </ol>
      {actualFailure ? (
        <p className="pw-first-failing">First failing step: <b>{STEP_LABELS[actualFailure]}</b>.</p>
      ) : !first ? (
        <p className="pw-first-failing">First failing step: <b>none</b>. All five steps passed.</p>
      ) : null}
    </>
  );
}

export type RoleKey = "follow_up" | "steer" | "stop" | "resume" | "skills";
const ROLE_ITEMS: readonly (readonly [string, RoleKey])[] = [
  ["Follow-up", "follow_up"], ["Steer", "steer"], ["Stop", "stop"], ["Resume", "resume"], ["Skills", "skills"],
];

/** Role capabilities, labelled individually: a working chat model can still be unsuitable for a role. */
export function RoleCapabilities({ engine, record, ready, limited }: {
  engine: EngineStatus;
  record: ProviderReadiness | null;
  ready: boolean;
  limited: boolean;
}) {
  const caps = record?.role_capabilities;
  const pill = (on: boolean) => {
    if (!caps) return <TonePill tone="muted" label="Unknown" />;
    if (!on) return <TonePill tone="muted" label="Unavailable" />;
    if (limited) return <TonePill tone="good" label="Declared" />;
    if (!ready) return <TonePill tone="wait" label="Declared · not verified" />;
    return <TonePill tone="good" label="Supported" />;
  };
  let fit: { tone: StatusTone; label: string };
  if (!caps) fit = { tone: "muted", label: "Unknown" };
  else {
    const all = ROLE_ITEMS.every(([, key]) => caps[key]);
    const first = record?.first_failing_step;
    if (limited) fit = { tone: "wait", label: all ? "Declared · not verified" : "Role limited" };
    else if (!ready) fit = { tone: "wait", label: first === "authenticated" && familyOf(engine) !== "deepseek" ? "Crew unavailable until sign-in" : "Crew unavailable" };
    else if (all) fit = { tone: "good", label: "Chat · Chief · Crew roles" };
    else fit = { tone: "wait", label: "Chat works · role limited" };
  }
  return (
    <div className="pw-caps" role="group" aria-label={`Role capabilities for ${engine.name}`}>
      {ROLE_ITEMS.map(([label, key]) => (
        <div key={key} className="pw-cap"><small>{label}</small><b>{pill(caps ? caps[key] : false)}</b></div>
      ))}
      <div className="pw-cap"><small>Role fit</small><b><TonePill tone={fit.tone} label={fit.label} /></b></div>
    </div>
  );
}
