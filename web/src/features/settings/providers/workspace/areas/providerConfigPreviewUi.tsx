/** Preview section, inline notice banner, and Apply focus tracking for ConfigArea (UX-727, UX-730). */
import { useEffect, useRef, type RefObject } from "react";
import type { ConfigChange } from "../../../../../generated/ConfigChange";
import type { ProviderConfigPreview } from "../../../../../generated/ProviderConfigPreview";
import type { ProviderConfigView } from "../../../../../generated/ProviderConfigView";
import { NativeButton } from "../../../../../ui/native";
import { Callout, TonePill } from "../providerReadinessUi";
import { McpPreviewTable } from "./mcp/providerConfigMcpUi";
import { changeText, type ConfigNotice } from "./providerConfigParts";

export function useApplyFocus({ target, busy, conflict, notice, preview, readOnly }: {
  target: string; busy: string | null; conflict: unknown; notice: ConfigNotice | null; preview: ProviderConfigPreview | null; readOnly: boolean;
}) {
  const applyButtonRef = useRef<HTMLButtonElement | null>(null);
  const inlineNoticeRef = useRef<HTMLDivElement | null>(null);
  const trackRef = useRef<{ triggeredFromControl: boolean; movedAway: boolean } | null>(null);
  const pendingRef = useRef<"retry" | "success" | "readonly" | null>(null);

  useEffect(() => { trackRef.current = null; pendingRef.current = null; }, [target]);

  useEffect(() => {
    const req = pendingRef.current;
    if (!req || busy !== null) return;
    if (conflict) { pendingRef.current = null; return; }
    const active = document.activeElement;
    const applyBtn = applyButtonRef.current;
    const safeToFocus = active === null || active === document.body || active === document.documentElement || active === applyBtn;
    if (req === "retry") {
      pendingRef.current = null;
      if (safeToFocus && applyBtn && !applyBtn.disabled && active !== applyBtn) applyBtn.focus({ preventScroll: true });
      return;
    }
    if (req === "readonly") {
      if (readOnly) { pendingRef.current = null; if (safeToFocus) inlineNoticeRef.current?.focus({ preventScroll: true }); }
      else if (!safeToFocus) pendingRef.current = null;
      return;
    }
    if (req === "success" && !applyBtn) {
      pendingRef.current = null;
      if (safeToFocus) inlineNoticeRef.current?.focus({ preventScroll: true });
    }
  }, [busy, conflict, notice, preview, readOnly]);

  const beginApply = () => {
    const btn = applyButtonRef.current;
    const active = document.activeElement;
    trackRef.current = { triggeredFromControl: btn !== null && (active === btn || btn.contains(active)), movedAway: false };
    pendingRef.current = null;
  };
  const consumeStillOnApply = () => {
    const track = trackRef.current;
    trackRef.current = null;
    const btn = applyButtonRef.current;
    const active = document.activeElement;
    return Boolean(track?.triggeredFromControl && !track.movedAway && btn !== null && (active === btn || btn.contains(active)));
  };
  const onApplyBlur = () => {
    if (trackRef.current?.triggeredFromControl) trackRef.current.movedAway = true;
  };
  const onApplyFocus = () => {
    if (trackRef.current?.triggeredFromControl) trackRef.current.movedAway = false;
  };
  const requestFocus = (next: "retry" | "success" | "readonly") => { pendingRef.current = next; };

  return { applyButtonRef, inlineNoticeRef, beginApply, consumeStillOnApply, onApplyBlur, onApplyFocus, requestFocus };
}

export function ConfigNoticeBanner({ notice, inline = false, noticeRef }: {
  notice: ConfigNotice; inline?: boolean; noticeRef?: RefObject<HTMLDivElement | null>;
}) {
  return (
    <div
      ref={noticeRef}
      tabIndex={inline ? -1 : undefined}
      className={inline ? "pw-config-inline-notice" : undefined}
      data-config-error={notice.tone}
      data-config-notice-placement={inline ? "inline" : "top"}
      role={notice.tone === "ok" ? "status" : "alert"}
    >
      <Callout title={notice.title} tone={notice.tone}>
        <p>{notice.text}</p>
      </Callout>
    </div>
  );
}

export function ConfigPreviewSection({
  view, fileLabel, preview, busy, inlineNotice, applyButtonRef, inlineNoticeRef, onApply, onApplyBlur, onApplyFocus, onDiscard,
}: {
  view: ProviderConfigView; fileLabel: string; preview: ProviderConfigPreview;
  busy: "preview" | "apply" | "reset" | "keep" | "restore" | null; inlineNotice: ConfigNotice | null;
  applyButtonRef: RefObject<HTMLButtonElement | null>; inlineNoticeRef: RefObject<HTMLDivElement | null>;
  onApply(): void; onApplyBlur(): void; onApplyFocus(): void; onDiscard(): void;
}) {
  const mcpCount = preview.mcp_changes?.length ?? 0;
  const totalChanges = preview.changes.length + mcpCount;
  const summaryParts = [
    preview.changes.length > 0 ? `${preview.changes.length} managed key${preview.changes.length === 1 ? "" : "s"}` : null,
    mcpCount > 0 ? `${mcpCount} MCP server change${mcpCount === 1 ? "" : "s"}` : null,
  ].filter(Boolean);
  const applyDisabled = (busy !== null && busy !== "apply") || preview.unchanged || !preview.config.generation;

  return (
    <>
      <h3 className="pw-h">Preview changes</h3>
      <div className="pw-box">
        <b>{fileLabel}</b>
        <p>
          {preview.unchanged
            ? "No change: the profile already has these values. Nothing would be written."
            : `${summaryParts.join(" and ")} ${totalChanges === 1 ? "is" : "are"} pending. Nothing is written yet.`}
        </p>
        {preview.mcp_changes && preview.mcp_changes.length > 0 ? <McpPreviewTable changes={preview.mcp_changes} /> : null}
        {preview.changes.length > 0 ? (
          <div className="pw-table-wrap">
            <table className="pw-table pw-preview-table" aria-label="Preview changes">
              <thead>
                <tr><th scope="col">Key</th><th scope="col">Profile before</th><th scope="col">Profile after</th><th scope="col">Effective before</th><th scope="col">Effective after</th></tr>
              </thead>
              <tbody>
                {preview.changes.map((change: ConfigChange) => (
                  <tr key={change.key}>
                    <th scope="row"><b>{view.managed_keys.find((entry) => entry.key === change.key)?.label ?? change.key}</b><small>{change.key}</small></th>
                    <td data-label="Profile before">{changeText(change.before)}</td>
                    <td data-label="Profile after"><b>{changeText(change.after)}</b></td>
                    <td data-label="Effective before">{changeText(change.effective_before)}</td>
                    <td data-label="Effective after">{changeText(change.effective_after)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : null}
        <div className="pw-tags">
          <TonePill tone={preview.preserves_comments ? "good" : "muted"} label={preview.preserves_comments ? "Comments preserved" : "Comments not applicable (JSON)"} />
          <TonePill tone="good" label="Unknown fields preserved" />
        </div>
        {preview.config.generation !== view.generation ? (
          <p className="pw-muted">This preview was prepared against an older generation; apply will ask the service to re-check it.</p>
        ) : null}
      </div>
      <div className="pw-controls">
        <NativeButton ref={applyButtonRef} size="sm" variant="primary" data-config-save busy={busy === "apply"} focusableWhenBusy disabled={applyDisabled} onBlur={onApplyBlur} onFocus={onApplyFocus} onClick={onApply}>Apply changes</NativeButton>
        <NativeButton size="sm" disabled={busy !== null} onClick={onDiscard}>Discard preview</NativeButton>
      </div>
      {inlineNotice ? <ConfigNoticeBanner notice={inlineNotice} inline noticeRef={inlineNoticeRef} /> : null}
    </>
  );
}
