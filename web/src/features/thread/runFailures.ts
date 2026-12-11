/** Engine failures whose answer is to send the message again.
 *
 * The words are the core's, word for word, and part of the run contract
 * (docs/engine-run-contract.md): a run that produced no assistant output
 * (crates/orbyn-core/src/conversation/runs/turn.rs, NO_REPLY), a run whose
 * conversation the engine no longer has (execute.rs), and transient provider
 * network/transport failures (diagnostics.rs, NETWORK_FAILURE_PREFIX).
 */
export const NO_REPLY_FAILURE = "No reply: the engine finished without answering. Send your message again.";
export const LOST_CONVERSATION_FAILURE = "The engine lost this conversation.";
export const NETWORK_FAILURE_PREFIX = "Could not reach the model provider";

const CREW_WAKE_PROMPT_RE = /^\s*<crew-bot-results\b[^>]*\btrust="data"[^>]*>/i;
const REFUSAL_FAILURE_RE =
  /\brefusal\b|refused (?:this request|to continue)|declined to continue|prohibited[_ ]content|content[- ]filter/i;

/** True when `text` is an internal Chief-of-Staff auto-wake note rather than a human turn. */
export function isCrewWakePrompt(text: string): boolean {
  return CREW_WAKE_PROMPT_RE.test(text);
}

/** Whether a failed run's message names a failure that resend answers. */
export function failureWantsResend(text: string): boolean {
  return (
    text === NO_REPLY_FAILURE ||
    text === LOST_CONVERSATION_FAILURE ||
    text.startsWith(NETWORK_FAILURE_PREFIX)
  );
}

/** Whether a failed run represents a provider/policy refusal where blindly replaying the same prompt will fail again. */
export function failureIsRefusal(text: string, code?: string | null): boolean {
  return code === "refusal" || code === "refused" || REFUSAL_FAILURE_RE.test(text);
}
