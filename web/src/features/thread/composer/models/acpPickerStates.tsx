import type { EngineStatus } from "../../../../api/types";
import { plain, type Gap } from "../../../enginehost";

/**
 * The ACP engine rows of the engine picker the frames `acp-status-picker-states` and `acp-status-picker-states-narrow` draw: a
 * Signed out or Start failed state row in the slot where the models would be (the Not verified word is `product/engines/notVerified`). Every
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
