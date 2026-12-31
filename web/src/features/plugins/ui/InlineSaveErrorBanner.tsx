import { useEffect, useLayoutEffect, useRef, type FocusEvent, type RefObject } from "react";
import { Button } from "../../../ui/controls";
import { useRetryRecoveryFocus } from "./useRetryRecoveryFocus";

const FOCUSABLE =
  "button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex]:not([tabindex='-1'])";

const isFocusDropped = (active: Element | null) =>
  !active || active === document.body || active === document.documentElement || !active.isConnected;

const canFocus = (el: HTMLElement | null | undefined): el is HTMLElement =>
  Boolean(el && el.isConnected && !el.matches(":disabled"));

export interface InlineSaveErrorBannerProps {
  message: string | null;
  controlKey?: string;
  targetLabel: string;
  retrying?: boolean;
  containerRef: RefObject<HTMLElement | null>;
  fallbackRef?: RefObject<HTMLElement | null>;
  recoveryTargetRef?: RefObject<HTMLElement | null>;
  onRetry: () => unknown;
  onDismiss: () => void;
}

/**
 * Inline save error banner placed directly beside a setting control with accessible alert,
 * Retry recovery focus, and focus-preserving dismissal.
 */
export function InlineSaveErrorBanner({
  message,
  controlKey,
  targetLabel,
  retrying = false,
  containerRef,
  fallbackRef,
  recoveryTargetRef,
  onRetry,
  onDismiss,
}: InlineSaveErrorBannerProps) {
  const bannerRef = useRef<HTMLDivElement | null>(null);
  const bannerFocusRef = useRef(false);
  const isError = Boolean(message);
  const retryFocus = useRetryRecoveryFocus({
    isError,
    refreshing: retrying,
    containerRef,
    fallbackRef,
    recoveryTargetRef,
  });

  useEffect(() => {
    if (!isError) return;
    const onPointerDown = (e: PointerEvent) => {
      if (e.target instanceof Node && !bannerRef.current?.contains(e.target)) bannerFocusRef.current = false;
    };
    const onWindowBlur = () => { bannerFocusRef.current = false; };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("blur", onWindowBlur);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("blur", onWindowBlur);
    };
  }, [isError]);

  useLayoutEffect(() => {
    if (isError || !bannerFocusRef.current) return;
    bannerFocusRef.current = false;
    if (!isFocusDropped(document.activeElement)) return;
    [recoveryTargetRef?.current, containerRef.current?.querySelector<HTMLElement>(FOCUSABLE), fallbackRef?.current]
      .find(canFocus)
      ?.focus({ preventScroll: true });
  }, [isError, containerRef, fallbackRef, recoveryTargetRef]);

  if (!message) return null;

  const handleBlurCapture = (e: FocusEvent<HTMLDivElement>) => {
    const next = e.relatedTarget;
    if (next instanceof Node && !bannerRef.current?.contains(next)) bannerFocusRef.current = false;
  };

  return (
    <div
      ref={bannerRef}
      className="plugins-banner plugins-banner-err"
      role="alert"
      data-voice-save-error={controlKey}
      onFocusCapture={() => { bannerFocusRef.current = true; }}
      onBlurCapture={handleBlurCapture}
    >
      <span>{message}</span>
      <div className="plugins-banner-actions">
        <Button small {...retryFocus.buttonProps(`saving ${targetLabel}`, onRetry)} />
        <Button
          small
          tone="quiet"
          aria-label={`Dismiss ${targetLabel} error`}
          onClick={onDismiss}
        >
          Dismiss
        </Button>
      </div>
    </div>
  );
}
