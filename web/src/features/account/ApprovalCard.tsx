import { Loader2 } from "lucide-react";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { ApiFailure } from "../../api/client";
import type { AccountApprovalView } from "../../generated/AccountApprovalView";
import { NativeButton } from "../../ui/native";
import { accountApi } from "./api";
import { Card } from "./Card";
import { DigitBoxes } from "./DigitBoxes";
import { useWaited } from "../../lib/motion";
import { useAccountTopic, useDocumentVisible, useVisibilityPoll } from "./useCountdown";

const POLL_MS = 2000;
/** The window stream topic of this computer's own sign-in request, pushed on each change. */
export const ACCOUNT_APPROVAL_TOPIC = "account-approval";
/** Failed looks in a row before the screen stops saying it is waiting. */
const LOOK_FAILURES = 3;
const triesText = (left: number) => `${left} ${left === 1 ? "try" : "tries"} left.`;

const isApproval = (value: unknown): value is AccountApprovalView | null =>
  value === null || (typeof value === "object" && typeof (value as { state?: unknown }).state === "string");

/**
 * This computer's own request to sign in, while a trusted device decides: a wait that says the request expires after ten
 * minutes (never a time left: the Engine does not expose one), then,
 * once a trusted device allows it, six boxes for the six digits that device shows. The digits are never shown here and
 * nothing is filled in: only the right ones sign in, and an allowed request never finishes by itself. The service
 * answers each look at the request, and counts the tries.
 */
export function ApprovalCard({ approval, onChanged, onBack }: { approval: AccountApprovalView; onChanged(): void; onBack(to: "sign-in" | "home"): void }) {
  const [shown, setShown] = useState(approval);
  const [failures, setFailures] = useState(0);
  const [busy, setBusy] = useState(false);
  const [typed, setTyped] = useState("");
  // Bumped when wrong digits cleared the boxes, so the first box is ready for typing again.
  const [attempt, setAttempt] = useState(0);
  const open = shown.state === "waiting" || shown.state === "enter_digits";
  const spinning = useWaited(shown.state === "waiting" || shown.state === "approved");
  // The waiting card takes the focus once; keeping tabIndex=-1 via headingRef prevents spinner or poll re-renders from dropping it.
  const waitingHeadingRef = useRef<HTMLHeadingElement>(null);
  const focusedWaitingRef = useRef(false);
  useEffect(() => {
    if (shown.state !== "waiting" || failures >= LOOK_FAILURES || focusedWaitingRef.current) return;
    focusedWaitingRef.current = true;
    const heading = waitingHeadingRef.current;
    if (!heading) return;
    const active = document.activeElement;
    const card = heading.closest("section");
    if (active && active !== document.body && active !== document.documentElement && !(card?.contains(active) ?? false)) return;
    heading.focus();
  }, [shown.state, failures]);
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const visible = useDocumentVisible();
  const live = useAccountTopic<unknown>(ACCOUNT_APPROVAL_TOPIC, open && visible, (event) => {
    if (!isApproval(event)) return;
    setFailures(0);
    if (event === null) changed.current();
    else setShown(event);
  });

  useVisibilityPoll(open && !live, POLL_MS, (isActive) =>
    accountApi
      .pollApproval()
      .then((next) => {
        if (!isActive()) return;
        setFailures(0);
        if (!next) return changed.current();
        setShown(next);
      })
      .catch(() => {
        if (!isActive()) return;
        setFailures((count) => count + 1);
      }),
  );

  const leave = async (to: "sign-in" | "home") => {
    setBusy(true);
    try {
      await accountApi.cancelSignIn();
    } catch (error) {
      // A request the service cannot be asked about again (a 4xx such as account_disabled) would make Cancel fail
      // for ever: only a lost connection or a server fault keeps the open request here to try again.
      const retryable = !(error instanceof ApiFailure) || error.status === 0 || error.status >= 500;
      if (open && retryable) {
        setFailures(LOOK_FAILURES);
        return;
      }
    } finally {
      setBusy(false);
    }
    onBack(to);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || typed.length !== 6) return;
    setBusy(true);
    try {
      const next = await accountApi.submitDigits(typed);
      setFailures(0);
      if (!next) return changed.current();
      setShown(next);
      // Wrong digits clear the boxes: the typed entry is never kept, and a new one starts in the first box.
      setTyped("");
      if (next.state === "enter_digits") setAttempt((count) => count + 1);
      if (next.state === "approved") changed.current();
    } catch {
      // The service could not be reached, so the entry was not used: the screen says it cannot check, and looks go on.
      setTyped("");
      setFailures(LOOK_FAILURES);
    } finally {
      setBusy(false);
    }
  };

  if (shown.state === "approved") {
    return (
      <Card focus title="Approved" lead="A device you trust allowed this sign-in. Finishing up…" label="Sign in · approve this device">
        <p className="ac-wait" role="status">
          <Loader2 size={12} strokeWidth={1.5} className="spin" aria-hidden />
          Signing you in…
        </p>
      </Card>
    );
  }
  if (shown.state === "timed_out") {
    return (
      <Card focus alert title="This request expired" lead="A request lasts 10 minutes. Open Orbyn on one of your trusted devices and try again. The digits change each time." label="Sign in · approve this device">
        <div className="ac-acts">
          <NativeButton variant="primary" disabled={busy} onClick={() => void leave("sign-in")}>Try again</NativeButton>
          <NativeButton disabled={busy} onClick={() => void leave("home")}>Back to Account</NativeButton>
        </div>
      </Card>
    );
  }
  if (shown.state === "locked") {
    return (
      <Card focus alert title="Too many tries. This request is closed." lead="No one is signed in on this device. If this was you, try again, or sign in from a device you already trust." label="Sign in · approve this device">
        <div className="ac-acts">
          <NativeButton variant="primary" disabled={busy} onClick={() => void leave("sign-in")}>Try again</NativeButton>
          <NativeButton disabled={busy} onClick={() => void leave("home")}>Back to Account</NativeButton>
        </div>
      </Card>
    );
  }
  if (shown.state === "denied") {
    // The Engine says nothing about why a request closed on the other side, so every such close reads the same.
    return <ClosedCard busy={busy} onLeave={(to) => void leave(to)} />;
  }
  if (failures >= LOOK_FAILURES) {
    // Looking has failed several times in a row. Nothing is closed: the request may still be waiting, and the looks go
    // on, so this reads neutral (no alert, no spinner) and goes back to waiting when one succeeds.
    return (
      <Card title="Couldn’t check this request." lead="This isn’t final: the request may still be waiting on your other device." label="Sign in · approve this device">
        <div className="ac-acts">
          <NativeButton disabled={busy} onClick={() => void leave("sign-in")}>Cancel</NativeButton>
        </div>
      </Card>
    );
  }
  if (shown.state === "enter_digits") {
    const wrong = shown.tries_left !== undefined;
    return (
      <Card focus={false} title="Type the digits from your other device" lead="Type the six digits shown on your other device." label="Sign in · approve this device">
        <form className="ac-form" onSubmit={(event) => void submit(event)}>
          <DigitBoxes value={typed} onChange={setTyped} disabled={busy} bad={wrong} resetKey={attempt} />
          {wrong ? (
            <p className="ac-tries" role="alert">
              <span className="ac-bad">Those digits don’t match.</span>
              <span className="ac-left">{triesText(shown.tries_left ?? 0)}</span>
            </p>
          ) : null}
          <p className="ac-wait ac-center">This request expires after ten minutes.</p>
          <div className="ac-acts">
            <NativeButton type="submit" variant="primary" busy={busy} disabled={busy || typed.length !== 6}>Continue</NativeButton>
            <NativeButton disabled={busy} onClick={() => void leave("sign-in")}>Cancel</NativeButton>
          </div>
        </form>
      </Card>
    );
  }
  return (
    <Card headingRef={waitingHeadingRef} title="Approve this sign-in on another device" lead="We asked your other devices to approve this one. Open Orbyn on a device you trust and allow it. That device then shows six digits to type here." label="Sign in · approve this device">
      <p className="ac-wait">
        {spinning ? <Loader2 size={12} strokeWidth={1.5} className="spin" aria-hidden /> : null}
        <span role="status">Waiting for approval</span> · this request expires after ten minutes
      </p>
      <div className="ac-acts">
        <NativeButton disabled={busy} onClick={() => void leave("sign-in")}>Cancel</NativeButton>
      </div>
    </Card>
  );
}

/** Every closed request, whichever side closed it: one neutral message, because the screen does not know which. */
function ClosedCard({ busy = false, onLeave }: { busy?: boolean; onLeave(to: "sign-in" | "home"): void }) {
  return (
    <Card focus alert title="Denied or cancelled." lead="A device you trust said no, or the request was cancelled. If this was you, try again, or sign in from a device you already trust." label="Sign in · approve this device">
      <div className="ac-acts">
        <NativeButton variant="primary" disabled={busy} onClick={() => onLeave("sign-in")}>Try again</NativeButton>
        <NativeButton disabled={busy} onClick={() => onLeave("home")}>Back to Account</NativeButton>
      </div>
    </Card>
  );
}
