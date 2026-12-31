import { Bell, Eye, Info, MapPin, Shield, Sun, Type, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode, type Ref } from "react";
import { createPortal } from "react-dom";
import { ApiFailure } from "../../../api/client";
import { canSendPersonKey } from "../../../api/personKey";
import { useAsync } from "../../../lib/useAsync";
import { IconButton } from "../../../ui/controls";
import { tabKeys } from "../../../ui/tabKeys";
import { useEscapeClose } from "../../../ui/useEscapeClose";
import type { Device } from "../contract";
import { plain } from "../model";
import { usePlannedApiVersion } from "../planned";
import {
  deviceToolsApi,
  toolsRouteMissing,
  useDeviceToolsApiVersion,
  type DeviceToolChange,
  type DeviceToolsState,
  type PushOutcome,
} from "../toolsApi";
import { DeviceToolsPlatforms } from "./DeviceToolsPlatforms";
import { AccessibilityPane } from "./ToolsAccessibility";
import { AppearancePane, TextPane } from "./ToolsAppearanceText";
import { LocationPane, PermissionsPane } from "./ToolsLocationPermissions";
import { PushPaneFor } from "./ToolsPush";
import "./tools.css";

export type ToolTab = "appearance" | "text" | "accessibility" | "location" | "permissions" | "push";

const TABS: readonly { id: ToolTab; label: string; icon: ReactNode }[] = [
  { id: "appearance", label: "Appearance", icon: <Sun size={14} aria-hidden /> },
  { id: "text", label: "Text", icon: <Type size={14} aria-hidden /> },
  { id: "accessibility", label: "Accessibility", icon: <Eye size={14} aria-hidden /> },
  { id: "location", label: "Location", icon: <MapPin size={14} aria-hidden /> },
  { id: "permissions", label: "Permissions", icon: <Shield size={14} aria-hidden /> },
  { id: "push", label: "Push", icon: <Bell size={14} aria-hidden /> },
];

const TABLIST_STYLE = { display: "flex", alignItems: "center", gap: 2 } as const;

const labelOf = (tab: ToolTab): string => TABS.find((one) => one.id === tab)?.label ?? "Device tools";

/** The read's two answers: the real state, or an older service whose read is `404` and whose Planned note is the answer. */
type ToolsRead = { state: DeviceToolsState; planned: false } | { state: null; planned: true };

async function readTools(id: string, signal: AbortSignal): Promise<ToolsRead> {
  try {
    return { state: await deviceToolsApi().read(id, signal), planned: false };
  } catch (error) {
    if (!toolsRouteMissing(error)) throw error;
    return { state: null, planned: true };
  }
}

const writeMessage = (error: unknown): string => {
  if (error instanceof ApiFailure) return plain(error.message, 200);
  if (error instanceof Error) return plain(error.message, 200);
  return "Couldn’t change that setting.";
};

/**
 * The Device tools button (H26). It starts with the plain "Device tools" label and reads `GET /api/devices/{id}/tools`
 * when the drawer opens. Only an actual `404` from that read flips the trigger to "Device tools (unavailable)" and
 * draws the unavailable note in the drawer; any other read failure says so and offers Try again. Nothing here touches
 * Orbyn's own appearance.
 */
export function DeviceToolsButton({ device }: { device: Device }) {
  const [open, setOpen] = useState(false);
  const [unavailable, setUnavailable] = useState(false);
  const [host, setHost] = useState<HTMLElement | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const drawerRef = useRef<HTMLElement>(null);
  const close = useCallback(() => {
    const active = document.activeElement;
    const focusInsideDrawer = active === null || active === document.body || (drawerRef.current?.contains(active) ?? false);
    setOpen(false);
    if (focusInsideDrawer) trigger.current?.focus();
  }, []);
  useEscapeClose(open, close, () => trigger.current);

  useEffect(() => { setUnavailable(false); }, [device.id]);
  useEffect(() => {
    if (!open) { setHost(null); return; }
    const panel = trigger.current?.closest(".dev");
    setHost(panel instanceof HTMLElement ? panel : document.body);
  }, [open]);

  const drawer = open && host
    ? <DeviceToolsDrawer drawerRef={drawerRef} device={device} onClose={close} floating={host === document.body} onAvailability={setUnavailable} />
    : null;

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="dev-tools-trigger"
        aria-expanded={open}
        aria-label={unavailable ? "Device tools (unavailable)" : "Device tools"}
        onClick={() => setOpen((held) => !held)}
      >
        {unavailable ? "Device tools (unavailable)" : "Device tools"}
      </button>
      {drawer && host ? createPortal(drawer, host) : null}
    </>
  );
}

/**
 * The drawer: the six tabs of the design plus the platform table. It reads the device's real tools state on open and
 * sends one typed change per control press behind one busy guard. Every control is marked Not verified until
 * Engineering checks it against simctl and adb; a control the service did not list is hidden. With a `404` read the body
 * is the one Planned unavailable note and no control. Writes are Person-only: without the desktop key every write
 * control is absent, while the read still draws its values.
 */
export function DeviceToolsDrawer({ device, initialTab = "appearance", onClose, floating = false, onAvailability, drawerRef }: {
  device: Device;
  initialTab?: ToolTab;
  onClose(): void;
  /** The preview and a standalone DeviceView have no `.dev` panel to sit in; the drawer then floats. */
  floating?: boolean;
  /** Told whether `/api/devices/{id}/tools` returned 404 (unavailable). */
  onAvailability?(unavailable: boolean): void;
  drawerRef?: Ref<HTMLElement>;
}) {
  const toolsSeen = useDeviceToolsApiVersion();
  const plannedSeen = usePlannedApiVersion();
  const [tab, setTab] = useState<ToolTab>(initialTab);
  const [view, setView] = useState<"tools" | "platforms">("tools");
  const [busy, setBusy] = useState(false);
  const [writeError, setWriteError] = useState("");
  const writing = useRef(false);
  const backToToolsRef = useRef<HTMLButtonElement>(null);
  const platformsInfoRef = useRef<HTMLButtonElement>(null);
  const moveViewFocusRef = useRef(false);
  const read = useAsync(`device-tools:${toolsSeen}:${plannedSeen}:${device.id}`, (signal) => readTools(device.id, signal));
  const data = read.status === "ready" ? read.data : null;
  const state = data?.state ?? null;
  const unavailable = data?.planned === true;
  const reading = read.status === "loading";
  const canWrite = canSendPersonKey();
  const setData = read.setData;

  useEffect(() => { setTab(initialTab); }, [initialTab, device.id]);
  useEffect(() => { setWriteError(""); }, [tab, device.id]);
  useEffect(() => { onAvailability?.(unavailable); }, [onAvailability, unavailable]);
  useEffect(() => {
    if (!moveViewFocusRef.current) return;
    moveViewFocusRef.current = false;
    if (view === "platforms") backToToolsRef.current?.focus();
    else platformsInfoRef.current?.focus();
  }, [view]);

  const toggleView = (next: "tools" | "platforms") => {
    const active = document.activeElement;
    moveViewFocusRef.current = active === backToToolsRef.current || active === platformsInfoRef.current || active === null || active === document.body;
    setView(next);
  };

  const apply = useCallback(async (change: DeviceToolChange) => {
    if (writing.current || !state || !canWrite) return;
    writing.current = true;
    setBusy(true);
    setWriteError("");
    try {
      const next = await deviceToolsApi().change(device.id, change);
      // The answer is the state read back after the write, so the drawer draws what the device actually did.
      if (next) setData({ state: next, planned: false });
    } catch (error) {
      setWriteError(writeMessage(error));
    } finally {
      writing.current = false;
      setBusy(false);
    }
  }, [canWrite, device.id, setData, state]);

  const sendPush = useCallback(async (app: string, payload: string): Promise<PushOutcome> => {
    return deviceToolsApi().push(device.id, { app, payload });
  }, [device.id]);

  const handleTabListKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    tabKeys(event, (at) => {
      const next = TABS[at];
      if (next) setTab(next.id);
    });
  };

  const panes = state ? (
    tab === "appearance" ? <AppearancePane state={state} platform={device.platform} busy={busy} canWrite={canWrite} onChange={(change) => void apply(change)} />
    : tab === "text" ? <TextPane state={state} platform={device.platform} busy={busy} canWrite={canWrite} onChange={(change) => void apply(change)} />
    : tab === "accessibility" ? <AccessibilityPane deviceId={device.id} platform={device.platform} />
    : tab === "location" ? <LocationPane state={state} platform={device.platform} busy={busy} canWrite={canWrite} onChange={(change) => void apply(change)} />
    : tab === "permissions" ? <PermissionsPane state={state} platform={device.platform} busy={busy} canWrite={canWrite} onChange={(change) => void apply(change)} />
    : <PushPaneFor platform={device.platform} state={state} busy={busy} canWrite={canWrite} onChange={(change) => void apply(change)} onSendPush={sendPush} />
  ) : null;

  return (
    <section ref={drawerRef} className={floating ? "dt-drawer dt-drawer-floating" : "dt-drawer"} role="region" aria-label="Device tools">
      <div className="dt-tabs">
        {view === "tools" ? <div role="tablist" aria-label="Device tools tabs" style={TABLIST_STYLE} onKeyDown={handleTabListKeyDown}>{TABS.map((one) => (
          <button
            key={one.id}
            type="button"
            role="tab"
            className="dt-tab"
            aria-selected={tab === one.id}
            tabIndex={tab === one.id ? 0 : -1}
            aria-label={one.label}
            title={one.label}
            onClick={() => setTab(one.id)}
          >
            {one.icon}
          </button>
        ))}</div> : null}
        <span className="dt-spacer" />
        <b className="dt-name">{view === "platforms" ? "Platforms" : labelOf(tab)}</b>
        {view === "platforms" ? (
          <button ref={backToToolsRef} type="button" className="dt-back" onClick={() => toggleView("tools")}>Back to tools</button>
        ) : (
          <IconButton ref={platformsInfoRef} label="What each platform can do" onClick={() => toggleView("platforms")}><Info size={14} aria-hidden /></IconButton>
        )}
        <IconButton label="Close tools" onClick={onClose}><X size={14} aria-hidden /></IconButton>
      </div>
      <div className="dt-body">
        {view === "platforms" ? <DeviceToolsPlatforms /> : reading ? (
          <p className="dt-note" role="status">Reading the device’s tools…</p>
        ) : read.status === "error" ? (
          <div className="dt-fail" role="alert">
            <span>Could not read the device’s tools. {plain(read.error.message, 200)}</span>
            <button type="button" className="dt-link" onClick={read.reload}>Try again</button>
          </div>
        ) : unavailable ? (
          <div className="dt-planned" role="status">
            <p>Device tools aren’t available on this service yet.</p>
          </div>
        ) : (
          <>
            {panes}
            {writeError ? <p className="dt-error" role="alert">{writeError}</p> : null}
          </>
        )}
      </div>
    </section>
  );
}

/** Re-exported so the preview can draw the table without the drawer chrome. */
export { DeviceToolsPlatforms };
