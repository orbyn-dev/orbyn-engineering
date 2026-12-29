import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import type { AccountApprovalRequest } from "../../generated/AccountApprovalRequest";
import { relativeTime } from "../../lib/format";
import { useAsync } from "../../lib/useAsync";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, StatusPill } from "../../ui/native";
import { accountApi } from "./api";
import { onAccountChange } from "./changes";
import { appLabel } from "./deviceCopy";
import { Failure } from "./Card";
import { useAccountTopic, useCountdown, useDocumentVisible, useVisibilityPoll, type Wait } from "./useCountdown";
import { ConfirmItsYou } from "./ConfirmItsYou";
import { NETWORK_TEXT, problemOf } from "./problem";

const POLL_MS = 5000;
/** The window stream topic of the waiting list: the `GET /api/account/approvals` answer, pushed on each change. */
export const ACCOUNT_APPROVAL_REQUESTS_TOPIC = "account-approvals";

const isApprovalRequests = (value: unknown): value is AccountApprovalRequest[] =>
  Array.isArray(value) && value.every((request) => typeof request === "object" && request !== null
    && typeof (request as { id?: unknown }).id === "string"
    && typeof (request as { device_name?: unknown }).device_name === "string");

/** The new devices waiting for this one: read once, followed on the window stream, and asked every 5 s only while it is not live. */
function useApprovals() {
  const read = useAsync("account-approvals", (signal) => accountApi.approvals(signal));
  const { reload, setData } = read;
  const visible = useDocumentVisible();
  useEffect(() => onAccountChange(reload), [reload]);
  const live = useAccountTopic<unknown>(ACCOUNT_APPROVAL_REQUESTS_TOPIC, visible, (event) => {
    if (isApprovalRequests(event)) setData(event);
  });
  useVisibilityPoll(!live, POLL_MS, () => reload());
  return read;
}

/** What went wrong with refusing or letting in: a request that is gone reads like any other close. */
function refusalText(error: unknown): string {
  const problem = problemOf(error);
  if (problem.kind === "network") return NETWORK_TEXT;
  if (problem.kind === "gone") return "Denied or cancelled.";
  return problem.kind === "other" ? problem.message : "Couldn’t answer this request. Nothing was changed.";
}

/** A device that asked to sign in, at the top of the Devices page, with Review and Don't allow. */
export function ApprovalRequests({ fallbackFocusRef }: { fallbackFocusRef?: RefObject<HTMLElement | null> } = {}) {
  const approvals = useApprovals();
  const [reviewing, setReviewing] = useState<AccountApprovalRequest | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const denyButtonRefs = useRef<Map<string, HTMLButtonElement | null>>(new Map());
  const pendingFocusRef = useRef<{ id: string; index: number } | null>(null);
  const list = useMemo(() => approvals.data ?? [], [approvals.data]);

  // The request ended (answered, given up, expired or finished by the digits) while its dialog was open.
  const ended = reviewing !== null && approvals.data !== null && !approvals.data.some((request) => request.id === reviewing.id);

  useEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || busy !== null || list.some((request) => request.id === pending.id)) return;
    pendingFocusRef.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && !(listRef.current?.contains(active) ?? false)) return;
    const next = list[Math.min(pending.index, list.length - 1)];
    if (next) denyButtonRefs.current.get(next.id)?.focus();
    else (headingRef.current ?? fallbackFocusRef?.current)?.focus();
  }, [busy, fallbackFocusRef, list]);

  const deny = async (request: AccountApprovalRequest, index: number) => {
    if (busy) return;
    setBusy(request.id);
    setProblem(null);
    pendingFocusRef.current = { id: request.id, index };
    try {
      await accountApi.deny(request.id);
    } catch (error) {
      if (problemOf(error).kind !== "gone") pendingFocusRef.current = null;
      setProblem(refusalText(error));
    }
    approvals.reload();
    setBusy(null);
  };

  const stale = approvals.status === "error";
  if (list.length === 0 && !problem && !reviewing && !stale) return null;
  return (
    <>
      {problem ? <Failure>{problem}</Failure> : null}
      <h3 ref={headingRef} tabIndex={-1} className="ac-devices-label">Sign-in requests</h3>
      {stale ? <div className="ac-loadfail">
        <Failure>Couldn’t check for new sign-ins.</Failure>
        <NativeButton size="sm" onClick={approvals.reload}>Refresh requests</NativeButton>
      </div> : null}
      <ul ref={listRef} className="ac-devs ac-waiting">
        {list.map((request, index) => (
          <li key={request.id} className="ac-row ac-dev" aria-label={`${request.device_name} asks to sign in`}>
            <div>
              <b>{request.device_name}</b>
              <small>asks to sign in</small>
              <small>{request.allowed ? "Waiting for the six digits" : "Waiting for approval"}{request.near ? ` · ${request.near}` : ""} · {relativeTime(request.asked_at)}</small>
            </div>
            <span className="ac-tags"><StatusPill tone="idle" label={appLabel(request)} /></span>
            <NativeButton ref={(node) => { if (node) denyButtonRefs.current.set(request.id, node); else denyButtonRefs.current.delete(request.id); }} size="sm" aria-label={`Don’t allow ${request.device_name}`} disabled={stale || busy !== null} onClick={() => void deny(request, index)}>Don’t allow</NativeButton>
            <NativeButton size="sm" variant="primary" aria-label={`Review ${request.device_name}`} disabled={stale || busy !== null || request.allowed} onClick={() => setReviewing(request)}>Review</NativeButton>
          </li>
        ))}
      </ul>
      {reviewing ? <ApprovePrompt request={reviewing} ended={ended} onClose={() => { setReviewing(null); approvals.reload(); }} /> : null}
    </>
  );
}

/**
 * A new sign-in to allow or refuse. Allow asks for the password for this request, and then shows six digits to type on the
 * new device: allowing never finishes the sign-in. The digits are held here only while the dialog is open and are never
 * kept or logged. Cancel on the digits closes the request.
 */
function ApprovePrompt({ request, ended, onClose }: { request: AccountApprovalRequest; ended: boolean; onClose(): void }) {
  const [confirming, setConfirming] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [refusing, setRefusing] = useState(false);
  const [digits, setDigits] = useState<{ text: string; wait: Wait | null } | null>(null);
  // The dialog closes when its request ends; the password step stays, so what it says about the request is read.
  useEffect(() => {
    if (ended && !confirming) onClose();
  }, [ended, confirming, onClose]);
  if (confirming) {
    return (
      <ConfirmItsYou
        action="approve_device"
        deviceId={request.id}
        subject={`To let ${request.device_name} sign in`}
        onConfirmed={async (nonce) => {
          const allowed = await accountApi.approve(request.id, nonce);
          // The Engine's count of the time left, when it gives one: shown only, never acted on.
          setDigits({ text: allowed.digits, wait: allowed.expires_in_secs === undefined ? null : { seconds: allowed.expires_in_secs, at: Date.now() } });
        }}
        onClose={() => setConfirming(false)}
      />
    );
  }
  const refuse = async () => {
    if (refusing) return;
    setRefusing(true);
    try {
      await accountApi.deny(request.id);
      onClose();
    } catch (error) {
      setProblem(refusalText(error));
      setRefusing(false);
    }
  };
  if (digits) return <DigitsDialog request={request} digits={digits.text} wait={digits.wait} refusing={refusing} problem={problem} onCancel={() => void refuse()} />;
  return (
    <Dialog
      title="New sign-in"
      onClose={onClose}
      footer={
        <>
          <NativeButton disabled={refusing} onClick={() => void refuse()}>Don’t allow</NativeButton>
          <NativeButton variant="primary" disabled={refusing} onClick={() => setConfirming(true)}>Allow</NativeButton>
        </>
      }
    >
      <p>Allow it only if you started this sign-in on that device.</p>
      <dl className="ac-facts">
        <dt>Device</dt>
        <dd>{`${appLabel(request)} on ${request.device_name}`}</dd>
        {request.near ? (
          <>
            <dt>Where</dt>
            <dd>{request.near}</dd>
          </>
        ) : null}
        <dt>Scope</dt>
        <dd>Access to all Orbyn apps on your account</dd>
        <dt>When</dt>
        <dd>{relativeTime(request.asked_at)}</dd>
      </dl>
      {problem ? <Failure>{problem}</Failure> : null}
    </Dialog>
  );
}

/** "418 207" read as digits in two groups: "4 1 8, 2 0 7". */
const spoken = (digits: string) => `Digits ${digits.split(" ").map((group) => [...group].join(" ")).join(", ")}`;

const clock = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;

/** The six digits to type on the new device. They change each time and are never shown on the new device. */
function DigitsDialog({ request, digits, wait, refusing, problem, onCancel }: { request: AccountApprovalRequest; digits: string; wait: Wait | null; refusing: boolean; problem: string | null; onCancel(): void }) {
  const left = useCountdown(wait);
  return (
    <Dialog title="Type these digits on the new device" onClose={onCancel} footer={<NativeButton disabled={refusing} onClick={onCancel}>Cancel</NativeButton>}>
      <p>Type these six digits on the {request.device_name} to finish the sign-in. Nothing is signed in until you do.</p>
      <div className="ac-digits">
        <b aria-label={spoken(digits)}>{digits}</b>
        <small>{left === null ? "This request expires after ten minutes." : `This request expires in ${clock(left)}.`}</small>
      </div>
      {problem ? <Failure>{problem}</Failure> : null}
    </Dialog>
  );
}
