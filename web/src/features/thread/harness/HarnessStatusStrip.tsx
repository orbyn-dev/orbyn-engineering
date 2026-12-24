import { ShieldAlert, SlidersHorizontal } from "lucide-react";
import { navigate, routeHref } from "../../../product/state/route";
import { StatusPill } from "../../../ui/native";
import type { HarnessChatStatus } from "./harnessStatus";
import "./harnessStatus.css";

export interface HarnessStatusStripProps {
  status: HarnessChatStatus;
  loading?: boolean;
}

export function HarnessStatusStrip({ status, loading = false }: HarnessStatusStripProps) {
  const routeLabel =
    status.routeLocality === "local"
      ? "Local loopback"
      : status.routeLocality === "remote"
        ? "Remote route"
        : null;

  const isAlert =
    status.disabled
    || status.rebindNeeded
    || status.missingProfile
    || status.verification === "restricted"
    || status.credentialRevoked;

  const toneAttr = status.disabled
    ? "disabled"
    : status.rebindNeeded || status.missingProfile || status.verification === "restricted" || status.credentialRevoked
      ? "restricted"
      : status.unconfigured || status.statusUnavailable || !status.toolsPermitted
        ? "limited"
        : "ready";

  const harnessHref = routeHref({ name: "settings", section: "harness" });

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
          <StatusPill tone={status.badge.tone} label={status.badge.label} />
          {loading ? (
            <span className="harness-chat-strip-loading" role="status">
              Checking connection…
            </span>
          ) : null}
        </div>
        <a
          className="harness-chat-strip-link"
          href={harnessHref}
          onClick={(event) => {
            if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
              event.preventDefault();
              navigate({ name: "settings", section: "harness" });
            }
          }}
        >
          <SlidersHorizontal size={12} aria-hidden />
          <span>{status.actionLabel}</span>
        </a>
      </div>
      <p className="harness-chat-strip-notice" role={isAlert ? "alert" : "status"}>
        {isAlert ? (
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
