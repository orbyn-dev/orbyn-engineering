import { useEffect, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { Bell } from "lucide-react";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { plain } from "../model";
import { NotVerified, type PushProps } from "./ToolsShared";
import { PUSH_INVALID, PUSH_LIMIT, PUSH_REFUSED, pushLength, validPushPayload } from "./pushPayload";

const SAMPLE_PAYLOAD = '{ "aps": { "alert": { "title": "Order shipped", "body": "Arrives Friday" } } }';

/** iOS keeps the editor; Android shows the same tab with its plain reason, as device-tools-push-android draws. */
export function PushPaneFor({ platform, ...props }: PushProps) {
  if (platform === "ios") return <PushEditor platform={platform} {...props} />;
  return <PushAndroid platform={platform} {...props} />;
}

function PushEditor({ state, busy, canWrite, onSendPush }: PushProps) {
  const apps = state.push.apps;
  const [payload, setPayload] = useState(SAMPLE_PAYLOAD);
  const [app, setApp] = useState(apps[0] ?? "");
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState("");
  useEffect(() => {
    if (!apps.includes(app)) setApp(apps[0] ?? "");
  }, [apps, app]);
  if (!state.controls.includes("push")) {
    return (
      <>
        <NotVerified />
        <p className="dt-note">Push is not available for this device.</p>
      </>
    );
  }
  const count = pushLength(payload);
  const over = count > PUSH_LIMIT;
  const disabled = busy || sending || !canWrite;
  const send = async () => {
    if (disabled || over || apps.length === 0 || app === "") return;
    setError("");
    setResult("");
    if (!validPushPayload(payload)) {
      setError(PUSH_INVALID);
      return;
    }
    setSending(true);
    try {
      const answer = await onSendPush(app, payload);
      if (answer.ok) setResult("Sent.");
      else setError(PUSH_REFUSED);
    } catch (failure) {
      setError(failure instanceof ApiFailure ? plain(failure.message, 200) : "The device did not accept the notification.");
    } finally {
      setSending(false);
    }
  };
  return (
    <>
      <NotVerified />
      {canWrite ? (
        <>
          <textarea
            className="dt-textarea"
            aria-label="Notification payload"
            value={payload}
            rows={4}
            disabled={disabled}
            onChange={(event) => { setPayload(event.target.value); setError(""); setResult(""); }}
          />
          <p className={over ? "dt-counter dt-counter-over" : "dt-counter"}>{`${count} / ${PUSH_LIMIT.toLocaleString("en-US")}`}</p>
          <div className="dt-push-row">
            <NativeSelect
              className="dt-select"
              ariaLabel="App"
              value={apps.length === 0 ? "" : app}
              placeholder="No apps installed"
              disabled={disabled || apps.length === 0}
              options={apps.length === 0
                ? [{ value: "", label: "No apps installed" }]
                : apps.map((one) => ({ value: one, label: one }))}
              onChange={setApp}
            />
            <span className="dt-spacer" />
            <NativeButton size="sm" disabled={disabled || over || apps.length === 0} onClick={() => void send()}>Send</NativeButton>
          </div>
        </>
      ) : (
        <p className="dt-note">Sending test notifications requires the desktop app.</p>
      )}
      {error ? <p className="dt-error" role="alert">{error}</p> : null}
      {result ? <p className="dt-ok" role="status">{result}</p> : null}
    </>
  );
}

function PushAndroid({ canWrite }: PushProps) {
  return (
    <>
      <NotVerified />
      <div className="dt-row">
        <span className="dt-row-icon" aria-hidden><Bell size={14} strokeWidth={1.5} /></span>
        <div className="dt-row-label">
          <b>Push notification</b>
          <small>Sending a test notification to the app</small>
        </div>
        <span className="dt-status">Not available on Android</span>
      </div>
      <div className="dt-push-row">
        {canWrite ? (
          <NativeSelect
            className="dt-select"
            ariaLabel="App"
            value=""
            placeholder="No apps installed"
            disabled
            options={[{ value: "", label: "No apps installed" }]}
            onChange={() => {}}
          />
        ) : null}
        <span className="dt-spacer" />
        {canWrite ? <NativeButton size="sm" disabled>Send</NativeButton> : null}
      </div>
    </>
  );
}
