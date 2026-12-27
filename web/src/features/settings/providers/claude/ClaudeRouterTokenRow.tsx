import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { toFailure } from "../../../../lib/useAsync";
import { NativeButton, StatusPill } from "../../../../ui/native";
import { SettingRow } from "../../rows/SettingRow";
import {
  deleteClaudeRouterToken,
  getClaudeRouterTokenStatus,
  saveClaudeRouterToken,
} from "./claudeAuthApi";
import "./claudeAuth.css";

export interface ClaudeRouterTokenRowProps {
  engineId: string;
  /** Compact layout for inline embedding inside the collapsible Claude row panel. */
  compact?: boolean;
}

/** Manages the per-instance ANTHROPIC_AUTH_TOKEN stored in the OS keychain. */
export function ClaudeRouterTokenRow({ engineId, compact = false }: ClaudeRouterTokenRowProps) {
  const [saved, setSaved] = useState<boolean | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [editing, setEditing] = useState(false);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const primaryButtonRef = useRef<HTMLButtonElement | null>(null);
  const pendingFocusRef = useRef<"input" | "trigger" | null>(null);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending) return;
    const active = document.activeElement;
    const droppedToBody = !active || active === document.body || active === document.documentElement;
    if (pending === "input") {
      if (!editing) return;
      pendingFocusRef.current = null;
      if (droppedToBody && inputRef.current && !inputRef.current.disabled) {
        inputRef.current.focus();
      }
      return;
    }
    if (editing || !loaded || busy) return;
    pendingFocusRef.current = null;
    if (droppedToBody && primaryButtonRef.current && !primaryButtonRef.current.disabled) {
      primaryButtonRef.current.focus();
    }
  }, [editing, saved, loaded, busy]);

  useEffect(() => {
    const controller = new AbortController();
    pendingFocusRef.current = null;
    setSaved(null);
    setLoaded(false);
    setEditing(false);
    setToken("");
    setError(null);
    getClaudeRouterTokenStatus(engineId, controller.signal)
      .then((res) => {
        if (!mountedRef.current || controller.signal.aborted) return;
        setSaved(Boolean(res.saved));
        setLoaded(true);
      })
      .catch((failure: unknown) => {
        if (!mountedRef.current || controller.signal.aborted) return;
        setSaved(null);
        setError(toFailure(failure).message);
        setLoaded(true);
      });
    return () => controller.abort();
  }, [engineId]);

  const handleSave = async (event: FormEvent) => {
    event.preventDefault();
    const trimmed = token.trim();
    if (!trimmed || busy) return;
    setBusy(true);
    setError(null);
    try {
      const res = await saveClaudeRouterToken(engineId, trimmed);
      if (!mountedRef.current) return;
      pendingFocusRef.current = "trigger";
      setSaved(Boolean(res.saved));
      setToken("");
      setEditing(false);
    } catch (failure) {
      if (mountedRef.current) setError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  };

  const handleClear = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const res = await deleteClaudeRouterToken(engineId);
      if (!mountedRef.current) return;
      pendingFocusRef.current = "trigger";
      setSaved(Boolean(res.saved));
      setToken("");
      setEditing(false);
    } catch (failure) {
      if (mountedRef.current) setError(toFailure(failure).message);
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  };

  const statusPill = (
    <StatusPill
      tone={saved === true ? "done" : loaded && saved === null ? "failed" : "idle"}
      label={!loaded ? "Checking…" : saved === true ? "Saved in keychain" : saved === false ? "Not set" : "Status unavailable"}
    />
  );

  const editor = editing ? (
    <form className="claude-router-editor" onSubmit={(event) => void handleSave(event)}>
      <input
        ref={inputRef}
        type="password"
        className="claude-auth-input"
        aria-label="Router auth token"
        placeholder="ANTHROPIC_AUTH_TOKEN"
        autoComplete="off"
        spellCheck={false}
        value={token}
        disabled={busy}
        onChange={(event) => setToken(event.target.value)}
      />
      <NativeButton
        size="sm"
        variant="primary"
        type="submit"
        busy={busy}
        disabled={busy || token.trim() === ""}
      >
        Save token
      </NativeButton>
      <NativeButton
        size="sm"
        variant="ghost"
        disabled={busy}
        onClick={() => {
          pendingFocusRef.current = "trigger";
          setEditing(false);
          setToken("");
          setError(null);
        }}
      >
        Cancel
      </NativeButton>
    </form>
  ) : (
    <div className="claude-router-actions">
      {statusPill}
      <NativeButton
        ref={primaryButtonRef}
        size="sm"
        variant="secondary"
        disabled={!loaded || busy}
        onClick={() => {
          pendingFocusRef.current = "input";
          setEditing(true);
          setError(null);
        }}
      >
        {saved ? "Replace token" : "Set token"}
      </NativeButton>
      {saved ? (
        <NativeButton
          size="sm"
          variant="ghost"
          busy={busy}
          disabled={busy}
          onClick={() => void handleClear()}
        >
          Clear token
        </NativeButton>
      ) : null}
    </div>
  );

  if (compact) {
    return (
      <div className="claude-router-compact">
        <div className="claude-router-compact-row">
          <span className="claude-router-compact-label">Router auth token</span>
          {editing ? null : editor}
        </div>
        {editing ? editor : null}
        {error ? (
          <p className="field-error claude-auth-error" role="alert">
            {error}
          </p>
        ) : null}
      </div>
    );
  }

  return (
    <SettingRow
      title="Router auth token"
      description="Stored in your OS keychain for ANTHROPIC_AUTH_TOKEN; never written to plain settings."
      error={error ?? undefined}
      stacked={editing}
    >
      {editor}
    </SettingRow>
  );
}
