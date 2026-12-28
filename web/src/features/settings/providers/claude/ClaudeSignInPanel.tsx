import { ExternalLink } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { toFailure } from "../../../../lib/useAsync";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../../ui/native";
import {
  cancelClaudeAuth,
  getClaudeAuthStatus,
  logoutClaudeAuth,
  startClaudeAuthLogin,
  submitClaudeAuthCode,
  type ClaudeAuthMethod,
} from "./claudeAuthApi";
import "./claudeAuth.css";

const DEFAULT_POLL_MS = 1500;

export const CLAUDE_AUTH_METHODS: readonly NativeSelectOption[] = [
  { value: "claudeai", label: "Claude subscription" },
  { value: "console", label: "Anthropic Console" },
  { value: "sso", label: "Single sign-on" },
];

interface ActiveFlow {
  flowId: string;
  state: string;
  url: string | null;
  acceptsCode: boolean;
}

export interface ClaudeSignInPanelProps {
  engineId: string;
  signedIn: boolean;
  onChanged?(): void;
  /** Override poll cadence in tests. */
  pollIntervalMs?: number;
}

function statusMessage(state: string, acceptsCode: boolean): string {
  if (state === "verifying") return "Verifying sign-in…";
  if (state === "waiting_code" || acceptsCode) return "Complete sign-in in your browser, then paste the one-time code below.";
  return "Waiting for browser sign-in…";
}

/** In-app Claude sign-in panel with method picker, browser link, remote code paste, polling, and sign-out. */
export function ClaudeSignInPanel({
  engineId,
  signedIn,
  onChanged,
  pollIntervalMs = DEFAULT_POLL_MS,
}: ClaudeSignInPanelProps) {
  const [method, setMethod] = useState<ClaudeAuthMethod>("claudeai");
  const [flow, setFlow] = useState<ActiveFlow | null>(null);
  const [code, setCode] = useState("");
  const [starting, setStarting] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [loggingOut, setLoggingOut] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [cancelNotice, setCancelNotice] = useState<string | null>(null);
  const signInBtnRef = useRef<HTMLButtonElement | null>(null);
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreSignInFocusRef = useRef(false);

  const onChangedRef = useRef(onChanged);
  onChangedRef.current = onChanged;

  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Reset active flow when switching to another engine/instance.
  useEffect(() => {
    setFlow(null);
    setCode("");
    setError(null);
    setCancelNotice(null);
    restoreSignInFocusRef.current = false;
  }, [engineId]);

  useEffect(() => {
    if (!restoreSignInFocusRef.current || cancelling || flow !== null) return;
    restoreSignInFocusRef.current = false;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    signInBtnRef.current?.focus();
  }, [cancelling, flow]);

  const activeFlowId = flow?.flowId ?? null;

  useEffect(() => {
    if (!activeFlowId) return;
    let cancelled = false;
    let timer: number | undefined;
    let controller: AbortController | null = null;

    const schedule = () => {
      if (cancelled) return;
      timer = window.setTimeout(() => {
        void poll();
      }, pollIntervalMs);
    };

    const poll = async () => {
      if (cancelled) return;
      controller = new AbortController();
      try {
        const status = await getClaudeAuthStatus(engineId, activeFlowId, controller.signal);
        if (cancelled || !mountedRef.current) return;
        if (status.state === "signed_in") {
          setFlow(null);
          setCode("");
          setError(null);
          onChangedRef.current?.();
          return;
        }
        if (status.state === "failed") {
          setFlow(null);
          setCode("");
          setError(status.error ?? "Sign-in failed.");
          return;
        }
        setFlow((prev) =>
          prev && prev.flowId === activeFlowId
            ? {
                flowId: status.flow_id,
                state: status.state,
                url: status.url ?? prev.url,
                acceptsCode: status.accepts_code,
              }
            : prev,
        );
        schedule();
      } catch (failure) {
        if (cancelled || !mountedRef.current) return;
        if (failure instanceof DOMException && failure.name === "AbortError") return;
        setFlow(null);
        setError(toFailure(failure).message);
      }
    };

    schedule();
    return () => {
      cancelled = true;
      if (timer !== undefined) window.clearTimeout(timer);
      controller?.abort();
    };
  }, [activeFlowId, engineId, pollIntervalMs]);

  const handleSignIn = useCallback(async () => {
    if (starting || loggingOut) return;
    setStarting(true);
    setError(null);
    setCancelNotice(null);
    setCode("");
    try {
      const started = await startClaudeAuthLogin(engineId, method);
      if (!mountedRef.current) return;
      if (started.url) {
        window.open(started.url, "_blank", "noopener,noreferrer");
      }
      if (started.state === "signed_in") {
        setFlow(null);
        onChangedRef.current?.();
        return;
      }
      if (started.state === "failed") {
        setFlow(null);
        setError("Sign-in failed.");
        return;
      }
      setFlow({
        flowId: started.flow_id,
        state: started.state,
        url: started.url,
        acceptsCode: started.accepts_code,
      });
    } catch (failure) {
      if (mountedRef.current) setError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) setStarting(false);
    }
  }, [engineId, loggingOut, method, starting]);

  const handleSubmitCode = useCallback(async (event: FormEvent) => {
    event.preventDefault();
    const trimmed = code.trim();
    if (!flow || !trimmed || submitting) return;
    setSubmitting(true);
    setError(null);
    try {
      await submitClaudeAuthCode(engineId, flow.flowId, trimmed);
      if (!mountedRef.current) return;
      setCode("");
      setFlow((prev) => (prev ? { ...prev, state: "verifying" } : prev));
    } catch (failure) {
      if (mountedRef.current) setError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) setSubmitting(false);
    }
  }, [code, engineId, flow, submitting]);

  const handleCancel = useCallback(async () => {
    if (!flow || cancelling) return;
    const active = document.activeElement;
    if (cancelBtnRef.current && (active === cancelBtnRef.current || cancelBtnRef.current.contains(active))) {
      restoreSignInFocusRef.current = true;
    }
    const flowId = flow.flowId;
    setCancelling(true);
    setError(null);
    setFlow(null);
    setCode("");
    try {
      await cancelClaudeAuth(engineId, flowId);
      if (mountedRef.current) setCancelNotice("Sign-in cancelled.");
    } catch (failure) {
      if (mountedRef.current) setError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) setCancelling(false);
    }
  }, [cancelling, engineId, flow]);

  const handleSignOut = useCallback(async () => {
    if (loggingOut || starting) return;
    setLoggingOut(true);
    setError(null);
    setCancelNotice(null);
    setFlow(null);
    setCode("");
    try {
      await logoutClaudeAuth(engineId);
      if (!mountedRef.current) return;
      onChangedRef.current?.();
    } catch (failure) {
      if (mountedRef.current) setError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) setLoggingOut(false);
    }
  }, [engineId, loggingOut, starting]);

  const busy = starting || cancelling || loggingOut;

  return (
    <div className="claude-auth-panel">
      <div className="claude-auth-controls">
        <NativeSelect
          ariaLabel="Sign-in method"
          className="claude-auth-method"
          options={CLAUDE_AUTH_METHODS}
          value={method}
          disabled={busy || flow !== null}
          onChange={(next) => {
            if (next === "claudeai" || next === "console" || next === "sso") {
              setMethod(next);
            }
          }}
        />
        <NativeButton
          ref={signInBtnRef}
          size="sm"
          variant={signedIn ? "secondary" : "primary"}
          busy={starting}
          disabled={busy || flow !== null}
          onClick={() => void handleSignIn()}
        >
          Sign in
        </NativeButton>
        {signedIn ? (
          <NativeButton
            size="sm"
            variant="ghost"
            busy={loggingOut}
            disabled={busy || flow !== null}
            onClick={() => void handleSignOut()}
          >
            Sign out
          </NativeButton>
        ) : null}
      </div>

      {flow ? (
        <div className="claude-auth-flow" role="status">
          <div className="claude-auth-flow-head">
            <span className="claude-auth-status">{statusMessage(flow.state, flow.acceptsCode)}</span>
            <NativeButton
              ref={cancelBtnRef}
              size="sm"
              variant="ghost"
              busy={cancelling}
              onClick={() => void handleCancel()}
            >
              Cancel
            </NativeButton>
          </div>

          {flow.url ? (
            <a
              className="claude-auth-link"
              href={flow.url}
              target="_blank"
              rel="noopener noreferrer"
            >
              Open sign-in page
              <ExternalLink size={12} strokeWidth={1.5} aria-hidden />
            </a>
          ) : null}

          {flow.acceptsCode ? (
            <form className="claude-auth-code-form" onSubmit={(event) => void handleSubmitCode(event)}>
              <input
                type="text"
                className="claude-auth-input"
                aria-label="One-time code"
                placeholder="Paste one-time code"
                autoComplete="off"
                spellCheck={false}
                value={code}
                disabled={submitting}
                onChange={(event) => setCode(event.target.value)}
              />
              <NativeButton
                size="sm"
                variant="primary"
                type="submit"
                busy={submitting}
                disabled={submitting || code.trim() === ""}
              >
                Submit code
              </NativeButton>
            </form>
          ) : null}
        </div>
      ) : null}

      {!flow && cancelNotice ? (
        <p className="claude-auth-status" role="status">
          {cancelNotice}
        </p>
      ) : null}

      {error ? (
        <p className="field-error claude-auth-error" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}
