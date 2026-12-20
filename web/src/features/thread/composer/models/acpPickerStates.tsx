import type { EngineStatus } from "../../../../api/types";
import { plain, type Gap } from "../../../enginehost";

/**
 * The ACP engine rows of the engine picker the frames `acp-status-picker-states` and `acp-status-picker-states-narrow` draw: a
 * Signed out or Start failed state row in the slot where the models would be (the Not verified word is `product/engines/notVerified`). The
 * service supplies startup diagnostics. This row never reads a credential.
 */

/** True when the engine's own sign-in is missing: the status says so, or its last start did. */
export const engineSignedOut = (engine: EngineStatus): boolean =>
  engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out";

/** DeepSeek uses API keys even when the service reports generic CLI guidance. */
function signedOutSentence(engine: EngineStatus): string {
  if (engine.id === "deepseek" || engine.id.startsWith("deepseek:") || engine.instance_of === "deepseek") {
    return "Check your API key in Settings → Providers → DeepSeek Harness → Connections.";
  }
  if (engine.start_issue?.kind === "signed_out" && engine.start_issue.message) return plain(engine.start_issue.message, 300);
  const command = engine.sign_in_command ? plain(engine.sign_in_command, 80) : null;
  return command ? `Run ${command}, then try again.` : "Sign in with the provider’s app, then try again.";
}

/**
 * The state row of an ACP engine that is installed but signed out or failed its last start; null for any other engine or state.
 */
export function acpStartGap(engine: EngineStatus): Gap | null {
  if (engine.tier !== "acp" || !engine.installed) return null;
  if (engine.start_issue?.kind === "failed") {
    return {
      kind: "cant_start",
      title: "Start failed",
      sentence: plain(engine.start_issue.message, 300),
      chip: { label: "Start failed", tone: "err" },
      action: null,
    };
  }
  if (engineSignedOut(engine)) {
    return {
      kind: "expired",
      title: "Signed out",
      sentence: signedOutSentence(engine),
      chip: { label: "Signed out", tone: "plain" },
      action: null,
    };
  }
  return null;
}
