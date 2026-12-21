import { ShieldAlert, SlidersHorizontal } from "lucide-react";
import { routeHref } from "../../../product/state/route";
import { StatusPill } from "../../../ui/native";
import {
  HARNESS_VERIFICATION_BADGES,
  type HarnessChatStatus,
} from "./harnessStatus";
import "./harnessStatus.css";

export interface HarnessStatusStripProps {
  status: HarnessChatStatus;
  loading?: boolean;
}

export function HarnessStatusStrip({ status, loading = false }: HarnessStatusStripProps) {
  const verificationBadge = status.disabled
    ? { label: "Disabled", tone: "failed" as const }
    : HARNESS_VERIFICATION_BADGES[status.verification];

  const routeLabel =
    status.routeLocality === "local"
      ? "Local loopback"
      : status.routeLocality === "remote"
        ? "Remote route"
        : null;

  const toneAttr = status.disabled
    ? "disabled"
    : status.verification === "restricted" || status.credentialRevoked
      ? "restricted"
      : !status.toolsPermitted
        ? "limited"
        : "ready";

  const providersHref = routeHref({ name: "settings", section: "providers" });

  return (
    <section
      className="harness-chat-strip"
      aria-label="Orbyn Harness status"
      data-harness-tone={toneAttr}
    >
      <div className="harness-chat-strip-head">
        <div className="harness-chat-strip-meta">
          <span className="harness-chat-strip-name">{status.profileName}</span>
          {status.modelId ? (
            <code className="harness-chat-strip-model">{status.modelId}</code>
          ) : null}
          {routeLabel ? (
            <span className="harness-chat-strip-badge">{routeLabel}</span>
          ) : null}
          <StatusPill tone={verificationBadge.tone} label={verificationBadge.label} />
          {loading ? (
            <span className="harness-chat-strip-loading" role="status">
              Checking connection…
            </span>
          ) : null}
        </div>
        <a className="harness-chat-strip-link" href={providersHref}>
          <SlidersHorizontal size={12} aria-hidden />
          <span>Settings → Providers</span>
        </a>
      </div>
      <p className="harness-chat-strip-notice" role={status.disabled ? "alert" : "status"}>
        {status.disabled || status.verification === "restricted" || status.credentialRevoked ? (
          <ShieldAlert size={13} className="harness-chat-strip-icon" aria-hidden />
        ) : null}
        <span>
          <strong className="harness-chat-strip-cap">{status.capabilitySummary}:</strong>{" "}
          {status.limitationNotice}
        </span>
      </p>
    </section>
  );
}
