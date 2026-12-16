import { useCallback, useEffect, useRef, useState } from "react";
import { toFailure } from "../../../lib/useAsync";
import { NativeButton, StatusPill } from "../../../ui/native";
import { request, type ConsumeResetCreditResponse, type ResetCreditOption, type ResetCredits } from "../api";

const q = encodeURIComponent;

function makeRequestId(creditId: string): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `${creditId}-${Date.now()}-${Math.random().toString(36).slice(2)}`;
}

export interface ClaudeResetCreditsProps {
  engineId?: string;
  onRedeemed?(): void;
}

/** Displays and redeems Claude cedar_ember reset credits with idempotent request_id retry handling. */
export function ClaudeResetCredits({ engineId = "claude", onRedeemed }: ClaudeResetCreditsProps) {
  const [data, setData] = useState<ResetCredits | null>(null);
  const [redeemingId, setRedeemingId] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{ kind: "ok" | "error"; text: string } | null>(null);

  const requestIdsRef = useRef<Map<string, string>>(new Map());
  const mountedRef = useRef(true);
  const onRedeemedRef = useRef(onRedeemed);
  onRedeemedRef.current = onRedeemed;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const load = useCallback((signal?: AbortSignal) => {
    request<ResetCredits>(
      "GET",
      `/api/engines/${q(engineId)}/reset-credits`,
      undefined,
      signal,
    )
      .then((res) => {
        if (!mountedRef.current || signal?.aborted) return;
        setData(res);
      })
      .catch(() => {
        if (!mountedRef.current || signal?.aborted) return;
        setData(null);
      });
  }, [engineId]);

  useEffect(() => {
    const controller = new AbortController();
    requestIdsRef.current.clear();
    setFeedback(null);
    load(controller.signal);
    return () => controller.abort();
  }, [load]);

  const handleRedeem = async (option: ResetCreditOption) => {
    if (redeemingId !== null) return;
    let requestId = requestIdsRef.current.get(option.credit_id);
    if (!requestId) {
      requestId = makeRequestId(option.credit_id);
      requestIdsRef.current.set(option.credit_id, requestId);
    }

    setRedeemingId(option.credit_id);
    setFeedback(null);
    try {
      const res = await request<ConsumeResetCreditResponse>(
        "POST",
        `/api/engines/${q(engineId)}/reset-credits/redeem`,
        { credit_id: option.credit_id, request_id: requestId },
      );
      if (!mountedRef.current) return;
      if (res.retryable) {
        setFeedback({
          kind: "error",
          text: res.message ?? "Could not redeem reset credit. Try again.",
        });
        return;
      }
      requestIdsRef.current.delete(option.credit_id);
      const isReset = res.outcome === "reset";
      setFeedback({
        kind: isReset ? "ok" : "error",
        text: res.message ?? (isReset ? "Usage window reset." : `Redemption outcome: ${res.outcome}`),
      });
      load();
      if (isReset) onRedeemedRef.current?.();
    } catch (failure) {
      if (!mountedRef.current) return;
      setFeedback({ kind: "error", text: toFailure(failure).message });
    } finally {
      if (mountedRef.current) setRedeemingId(null);
    }
  };

  const options = data?.options ?? [];
  if (!data || (data.available_count <= 0 && options.length === 0 && !feedback)) {
    return null;
  }

  return (
    <div className="claude-reset-credits" role="region" aria-label="Reset credits">
      {options.map((option) => (
        <div key={option.credit_id} className="limit-win limit-win-plain">
          <div>
            <b>{option.label}</b>
            <small>
              {option.description}
              {option.available_count > 0 ? ` · ${option.available_count} available` : ""}
            </small>
          </div>
          <span className="limit-end">
            {option.available_count > 0 ? (
              <NativeButton
                size="sm"
                variant="secondary"
                busy={redeemingId === option.credit_id}
                disabled={redeemingId !== null}
                onClick={() => void handleRedeem(option)}
              >
                Redeem
              </NativeButton>
            ) : (
              <StatusPill tone="idle" label="None left" />
            )}
          </span>
        </div>
      ))}
      {feedback ? (
        <p
          className={feedback.kind === "error" ? "field-error" : "limit-intro"}
          role={feedback.kind === "error" ? "alert" : "status"}
        >
          {feedback.text}
        </p>
      ) : null}
    </div>
  );
}
