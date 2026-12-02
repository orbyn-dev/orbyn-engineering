import { useEffect, useState } from "react";
import { request } from "../../../api/client";
import type { EngineStatus } from "../../../api/types";
import type { ProviderList } from "../../../generated/ProviderList";
import { plain, type Gap } from "../../enginehost";

/**
 * The ACP engine rows of the engine picker the frames `acp-status-picker-states` and `acp-status-picker-states-narrow` draw: a
 * Signed out or Start failed state row in the slot where the models would be, and the Not verified word beside the name. Every
 * sentence is Orbyn's own, written by the service in `start_issue`; nothing here reads an agent's output or a credential.
 */

/** True when the engine's own sign-in is missing: the status says so, or its last start did. */
export const engineSignedOut = (engine: EngineStatus): boolean =>
  engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out";

/** The sentence for a signed-out ACP engine when the service sent none: with its command, or the engine's own app. */
function signedOutSentence(engine: EngineStatus): string {
  const name = plain(engine.name, 60);
  const command = engine.sign_in_command ? plain(engine.sign_in_command, 80) : null;
  return command ? `${name} isn't signed in. Run ${command}, then try again.` : `${name} isn't signed in. Sign in with its own app, then try again.`;
}

/**
 * The state row of an ACP engine that is installed but signed out or failed its last start; null for any other engine or state.
 * Neither state has an action: the person signs in outside Orbyn, and no route starts an engine.
 */
export function acpStartGap(engine: EngineStatus): Gap | null {
  if (engine.tier !== "acp" || !engine.installed) return null;
  if (engine.start_issue?.kind === "failed") {
    return {
      kind: "cant_start",
      title: "Start failed",
      // The service has no route that starts an engine: it starts when a task or thread runs on it, and `start_issue` is what its last
      // start said. A button here would only reread that, so the row says where the person can look instead.
      sentence: `${plain(engine.start_issue.message, 300)} Open Settings > Providers to start it.`,
      chip: { label: "Start failed", tone: "err" },
      action: null,
    };
  }
  if (engineSignedOut(engine)) {
    const message = engine.start_issue?.kind === "signed_out" ? engine.start_issue.message : "";
    return {
      kind: "expired",
      title: "Signed out",
      sentence: message ? plain(message, 300) : signedOutSentence(engine),
      chip: { label: "Signed out", tone: "plain" },
      action: null,
    };
  }
  return null;
}

/**
 * The ids the service's provider list labels Not verified. Read only while an ACP engine is listed; a failed read leaves the
 * set empty, so the word is never drawn on a guess.
 */
export function useNotVerified(engines: readonly EngineStatus[]): ReadonlySet<string> {
  const wanted = engines.some((engine) => engine.tier === "acp");
  const [ids, setIds] = useState<ReadonlySet<string>>(() => new Set());
  useEffect(() => {
    if (!wanted) return;
    const controller = new AbortController();
    request<ProviderList>("GET", "/api/providers", undefined, controller.signal)
      .then((list) => setIds(new Set(list.providers.filter((entry) => entry.labels.includes("not_verified")).map((entry) => entry.id))))
      .catch(() => undefined);
    return () => controller.abort();
  }, [wanted]);
  return ids;
}

/** The word beside an engine's name in the picker's heading, after Unmanaged. */
export function NotVerifiedLabel({ show, id }: { show: boolean; id: string }) {
  return show ? <span id={id} className="pill not-verified-label">Not verified</span> : null;
}

/** The id the group's `aria-describedby` points at, so the word reaches a screen reader though the heading is hidden from it. */
export const notVerifiedId = (engine: string): string => `not-verified-${engine}`;
