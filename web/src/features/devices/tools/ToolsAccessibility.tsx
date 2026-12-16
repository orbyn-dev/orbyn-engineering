import { Eye, Loader2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { useWaited } from "../../../lib/motion";
import { NativeButton, StatusPill } from "../../../ui/native";
import { plain } from "../model";
import { deviceToolsApi, useDeviceToolsApiVersion, type DeviceElement, type DeviceElements } from "../toolsApi";
import { NotVerified, Switch } from "./ToolsShared";

/** The platform's reason on iOS: the service has no command that reads the element tree there. */
const IOS_REASON = "iOS has no command that reads the element tree.";

const box = (one: DeviceElement): string => {
  const { left, top, right, bottom } = one.bounds;
  return `${one.role} · ${right - left} × ${bottom - top} · at ${left}, ${top}`;
};

const failure = (error: unknown): string => {
  if (error instanceof ApiFailure) return plain(error.message, 200);
  if (error instanceof Error) return plain(error.message, 200);
  return "Could not read the screen.";
};

/**
 * Show elements (H26). On Android the tab lists what the screen shows now, one row for each labelled element in the
 * service's screen-tree order, and nothing reads by itself: the first read and every later one is the person pressing
 * Read again. A read in flight disables the button (and a ref stops a second click in the same tick); an earlier list
 * stays dimmed under the working line. The service's own sentence is drawn in red under the header on a failure.
 * On iOS the tab keeps one disabled, dimmed Show elements row with its reason, and never asks the service.
 */
export function AccessibilityPane({ deviceId, platform }: { deviceId: string; platform: "android" | "ios" }) {
  if (platform === "ios") {
    return (
      <>
        <NotVerified />
        <div className="dt-row dt-row-access-ios">
          <Switch
            className="dt-toggle"
            label="Show elements"
            description={IOS_REASON}
            on={false}
            disabled
            onChange={() => {}}
          />
          <StatusPill tone="idle" label="Unavailable" />
        </div>
      </>
    );
  }
  return <ElementsList deviceId={deviceId} />;
}

function ElementsList({ deviceId }: { deviceId: string }) {
  const apiSeen = useDeviceToolsApiVersion();
  const [list, setList] = useState<DeviceElements | null>(null);
  const [reading, setReading] = useState(false);
  const [error, setError] = useState("");
  const running = useRef(false);
  const controller = useRef<AbortController | null>(null);
  const waited = useWaited(reading);

  // A different device is a different screen: drop the list and stop any read still out for the old one.
  useEffect(() => {
    setList(null);
    setError("");
    setReading(false);
    running.current = false;
    return () => { controller.current?.abort(); };
  }, [deviceId, apiSeen]);

  const readAgain = useCallback(async () => {
    if (running.current) return;
    running.current = true;
    setReading(true);
    setError("");
    const own = new AbortController();
    controller.current = own;
    try {
      const next = await deviceToolsApi().elements(deviceId, own.signal);
      if (own.signal.aborted) return;
      setList(next);
    } catch (caught) {
      if (own.signal.aborted) return;
      setError(failure(caught));
    } finally {
      if (!own.signal.aborted) {
        running.current = false;
        setReading(false);
      }
    }
  }, [deviceId]);

  const count = list?.elements.length ?? 0;
  const summary = reading ? "Read in progress"
    : error ? "Could not read the screen"
    : list === null ? "Not read yet"
    : list.truncated ? `${count} elements, more were on the screen`
    : `${count} ${count === 1 ? "element" : "elements"} on the screen now`;

  return (
    <>
      <NotVerified />
      <div className="dt-row">
        <div className="dt-row-label">
          <b>Elements on screen</b>
          <small role="status">{summary}</small>
        </div>
        <NativeButton size="sm" disabled={reading} onClick={() => void readAgain()}>Read again</NativeButton>
      </div>
      {error ? <p className="dt-error" role="alert">{error}</p> : null}
      {reading ? (
        <div className="dt-row">
          <div className="dt-row-label">
            <b>{waited ? <Loader2 size={13} strokeWidth={1.5} className="spin dt-spin" aria-hidden /> : null}Reading the screen…</b>
            <small>Asking the device what it shows</small>
          </div>
        </div>
      ) : null}
      {list ? (
        <div className={reading ? "dt-elements-dim" : undefined} aria-busy={reading}>
          {list.elements.length === 0 ? (
            <div className="dt-row"><div className="dt-row-label"><small>Nothing on the screen has a label.</small></div></div>
          ) : (
            <ul className="dt-element-list" aria-label="Elements on screen">
              {list.elements.map((one, index) => (
                <li className="dt-row" key={index}>
                  <span className="dt-row-icon" aria-hidden><Eye size={14} strokeWidth={1.5} /></span>
                  <div className="dt-row-label"><b>{one.label}</b><small>{box(one)}</small></div>
                </li>
              ))}
            </ul>
          )}
          {list.truncated ? <div className="dt-row"><div className="dt-row-label"><small>{`Showing the first ${count} elements.`}</small></div></div> : null}
        </div>
      ) : null}
    </>
  );
}
