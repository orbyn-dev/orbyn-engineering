import { MoreHorizontal, RefreshCw, Smartphone } from "lucide-react";
import "../../styles/thread-ask.css";
import "../../styles/thread-panels.css";
import "../../styles/panels/panel-surface.css";
import "../../styles/toolcalls.css";
import "../../styles/detailsCard.css";
import "../../styles/panelTabs.css";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../api/client";
import { useUi } from "../../product/state/ui";
import { IconButton } from "../../ui/controls";
import { NativeButton, StatusPill } from "../../ui/native";
import { Menu, type MenuItem } from "../../ui/Menu";
import { Presence } from "../../ui/Presence";
import { devicesApi, useApiVersion, useDevices } from "./api";
import type { Device } from "./contract";
import { DevicesAgentRequest } from "./agent/AgentRequests";
import { DeviceTabs } from "./DeviceTabs";
import { DeviceView } from "./DeviceView";
import { plain, platformLabel, stateLabel } from "./model";
import { usePlannedSupport } from "./planned";
import { SetupHub } from "./setup/SetupHub";
import { ToolVersions } from "./setup/ToolVersions";
import "./devices.css";

type View = "devices" | "setup" | "versions";

const floatPlace = { x: 24, y: 80, width: 360 };

/** Shared device list row body for the Devices panel list and the live preview list. */
export function DeviceRowContent({ device, showIcon = true }: { device: Device; showIcon?: boolean }) {
  const meta = `${platformLabel(device.platform)} ${plain(device.version, 16)}`.trim();
  return (
    <>
      {showIcon ? <Smartphone size={14} strokeWidth={1.5} className="dev-row-icon" aria-hidden /> : null}
      <span className="dev-row-main">
        <span className="dev-name">{plain(device.name, 60)}</span>
        <span className="dev-row-meta">
          <span className="dev-meta">{meta}</span>
          {device.foldable ? <StatusPill tone="idle" label="Foldable" /> : null}
          <span className="dev-state" data-state={device.state}>{stateLabel(device.state)}</span>
        </span>
      </span>
    </>
  );
}

/**
 * The Devices tab (docs/devices.md, Beta, hidden until the service answers). It holds the list the service gave,
 * the setup hub when no platform is available, per-device tabs (the person's labels live in the UI preferences),
 * the one device's stage and toolbar, and the tool-version page (its latest-tested check is Planned). Device ids come
 * only from the list; the web never types one. Every action is one Person-class write, one at a time.
 */
export function DevicesPanel({ threadId = "", initialTabMenu = false }: { threadId?: string; initialTabMenu?: boolean }) {
  const seen = useApiVersion();
  const { list, error: listError, settled, reload } = useDevices();
  const stored = useUi((state) => state.devices);
  const setPrefs = useUi((state) => state.setPrefs);
  const [view, setView] = useState<View | null>(null);
  // "Setup and tools…" opens the hub on step 1, "Agent access…" opens it on step 3.
  const [hubStep, setHubStep] = useState<1 | 3>(1);
  const [overrides, setOverrides] = useState<ReadonlyMap<string, Device>>(new Map());
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set());
  const [notice, setNotice] = useState("");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  const writing = useRef(false);
  const panelRef = useRef<HTMLElement>(null);
  const menuButtonRef = useRef<HTMLButtonElement>(null);
  const emptyActionsRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const restoreListFocusRef = useRef(false);
  const subpageOpenerRef = useRef<"menu" | "empty-setup" | "tabs" | null>(null);
  const restoreBackFocusRef = useRef(false);
  const openHub = (step: 1 | 3, opener: "menu" | "empty-setup" | "tabs" = "menu") => {
    subpageOpenerRef.current = opener;
    setHubStep(step);
    setView("setup");
  };
  const openVersions = () => {
    subpageOpenerRef.current = "menu";
    setView("versions");
  };
  const returnToDevices = () => {
    const activeEl = document.activeElement;
    if (
      !activeEl ||
      activeEl === document.body ||
      activeEl === document.documentElement ||
      (panelRef.current?.contains(activeEl) ?? false)
    ) {
      restoreBackFocusRef.current = true;
    }
    setView("devices");
  };
  const [menu, setMenu] = useState<{ x: number; y: number; trigger: HTMLButtonElement } | null>(null);
  const suppressMenuClickRef = useRef(false);
  const setupSupported = usePlannedSupport();
  const [showList, setShowList] = useState(false);

  const devices = (list?.devices ?? []).filter((device) => !gone.has(device.id)).map((device) => overrides.get(device.id) ?? device);
  const platforms = list?.platforms ?? [];
  const anyAvailable = platforms.length === 0 || platforms.some((one) => one.available);
  const active = stored.active && devices.some((one) => one.id === stored.active) ? stored.active : null;
  const device = devices.find((one) => one.id === active) ?? null;
  const open = stored.open.filter((id) => devices.some((one) => one.id === id));

  // The first time the tab opens the hub, or the list when a platform is usable. The hub needs the Planned setup
  // client; without it the list keeps the platform sentences the contract defines. A person who chose a view keeps it.
  useEffect(() => {
    if (view !== null || list === null || setupSupported === null) return;
    setView(!anyAvailable && setupSupported ? "setup" : "devices");
  }, [view, list, anyAvailable, setupSupported]);

  const save = (next: { open?: string[]; active?: string | null; names?: Record<string, string>; float?: typeof stored.float }) => {
    setPrefs({ devices: { ...stored, ...next } });
  };

  const openDevice = (id: string) => {
    const nextOpen = open.includes(id) ? open : [...open, id].slice(-12);
    save({ open: nextOpen, active: id });
    setShowList(false);
    setFailure("");
    setNotice("");
  };

  const closeDevice = (id: string) => {
    const next = open.filter((one) => one !== id);
    if (next.length === 0) {
      const activeEl = document.activeElement;
      if (activeEl === null || activeEl === document.body || (panelRef.current?.contains(activeEl) ?? false)) {
        restoreListFocusRef.current = true;
      }
    }
    const nextActive = stored.active === id ? next[0] ?? null : stored.active;
    save({ open: next, active: nextActive, float: stored.float?.id === id ? null : stored.float });
  };

  useEffect(() => {
    if (!restoreListFocusRef.current || open.length > 0 || showList) return;
    restoreListFocusRef.current = false;
    const activeEl = document.activeElement;
    if (activeEl !== null && activeEl !== document.body) return;
    listRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
  }, [open.length, showList, devices.length]);

  useLayoutEffect(() => {
    if (view !== "devices" || !restoreBackFocusRef.current) return;
    restoreBackFocusRef.current = false;
    const opener = subpageOpenerRef.current;
    subpageOpenerRef.current = null;
    const activeEl = document.activeElement;
    if (activeEl && activeEl !== document.body && activeEl !== document.documentElement && activeEl.isConnected) return;
    const target =
      (opener === "empty-setup" ? emptyActionsRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)") : null) ??
      (opener === "tabs" ? panelRef.current?.querySelector<HTMLButtonElement>('[role="tab"][aria-selected="true"]:not(:disabled)') : null) ??
      menuButtonRef.current ??
      panelRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)");
    target?.focus();
  }, [view]);

  const rename = (id: string, value: string) => {
    const names = { ...stored.names };
    const label = value.trim().slice(0, 60);
    if (label === "") delete names[id];
    else names[id] = label;
    save({ names });
  };

  const goneDevice = (id: string, message = "") => {
    setGone((held) => new Set(held).add(id));
    setOverrides((held) => { const next = new Map(held); next.delete(id); return next; });
    save({ open: open.filter((one) => one !== id), active: open.filter((one) => one !== id)[0] ?? null, float: stored.float?.id === id ? null : stored.float });
    setNotice(plain(message, 200));
    reload();
  };

  const shutdown = async (target: Device) => {
    if (writing.current) return;
    writing.current = true;
    setBusy(true);
    setFailure("");
    try {
      const result = await devicesApi().act(target.id, { type: "power_off" });
      if (result.device && result.device.id === target.id) {
        setOverrides((held) => new Map(held).set(target.id, { ...target, ...result.device }));
      }
    } catch (error) {
      if (error instanceof ApiFailure && error.code === "device_not_found") goneDevice(target.id, error.message);
      else setFailure(error instanceof ApiFailure ? plain(error.message, 200) : "Something went wrong.");
    } finally {
      writing.current = false;
      setBusy(false);
    }
  };

  const onChanged = (next: Device) => setOverrides((held) => new Map(held).set(next.id, next));
  const refresh = () => { setOverrides(new Map()); setGone(new Set()); setNotice(""); setFailure(""); reload(); };

  if (list === null && !listError) return settled ? null : <section className="dev" aria-busy="true" aria-label="Devices" />;
  if (list === null) return <section className="dev"><p className="field-error" role="alert">{plain(listError?.message, 200)}</p></section>;

  const menuItems: MenuItem[] = [
    { label: "Setup and tools…", onSelect: () => openHub(1, "menu") },
    { label: "Tool versions…", onSelect: openVersions },
    { label: "Agent access…", onSelect: () => openHub(3, "menu") },
    { label: "All devices", separatorBefore: true, onSelect: () => { setShowList(true); setFailure(""); } },
  ];

  return (
    <section ref={panelRef} className="dev" aria-label="Devices">
      <div className="dev-head">
        <div className="dev-head-title">
          <b>Devices</b>
          <StatusPill tone="preview" label="Beta" />
        </div>
        <div className="dev-head-actions">
          {view !== "devices" ? <NativeButton size="sm" variant="ghost" onClick={returnToDevices}>Back to devices</NativeButton> : null}
          <IconButton label="Refresh devices" onClick={refresh} disabled={busy}>
            <RefreshCw size={14} strokeWidth={1.5} aria-hidden />
          </IconButton>
          <IconButton
            ref={menuButtonRef}
            label="Devices menu"
            aria-haspopup="menu"
            aria-expanded={menu !== null}
            onPointerDown={(event) => {
              if (event.button === 0) suppressMenuClickRef.current = menu !== null;
            }}
            onKeyDown={() => {
              suppressMenuClickRef.current = false;
            }}
            onBlur={() => {
              suppressMenuClickRef.current = false;
            }}
            onClick={(event) => {
              if (suppressMenuClickRef.current) {
                suppressMenuClickRef.current = false;
                return;
              }
              const rect = event.currentTarget.getBoundingClientRect();
              setMenu(menu ? null : { x: rect.right - 200, y: rect.bottom + 4, trigger: event.currentTarget });
            }}
          >
            <MoreHorizontal size={14} strokeWidth={1.5} aria-hidden />
          </IconButton>
        </div>
      </div>
      {menu ? <Presence><Menu x={menu.x} y={menu.y} trigger={menu.trigger} label="Devices menu" items={menuItems} onClose={() => setMenu(null)} /></Presence> : null}
      <DevicesAgentRequest deviceName={(id) => devices.find((one) => one.id === id)?.name ?? id} />

      {view === "setup" ? (
        <SetupHub
          initialStep={hubStep}
          key={`setup:${seen}:${hubStep}:${platforms.map((one) => `${one.platform}:${one.available}`).join(",")}`}
          platforms={platforms}
          deviceToOpen={device ?? devices[0] ?? null}
          onOpen={(id) => { returnToDevices(); if (id) openDevice(id); }}
          onClose={returnToDevices}
        />
      ) : view === "versions" ? (
        <ToolVersions onBack={returnToDevices} />
      ) : (
        <>
          {platforms.filter((one) => !one.available).map((one) => (
            <p className="dev-note" role="status" key={one.platform}><b>{platformLabel(one.platform)}</b> <span>{plain(one.message || "Not available on this computer.", 160)}</span></p>
          ))}
          {notice ? <p className="dev-note" role="status">{notice}</p> : null}
          {failure ? <p className="field-error" role="alert">{failure}</p> : null}
          {open.length > 0 && !showList ? (
            <>
              <DeviceTabs
                devices={devices}
                open={open}
                active={active}
                names={stored.names}
                busy={busy}
                initialMenu={initialTabMenu}
                onSelect={openDevice}
                onClose={closeDevice}
                onRename={rename}
                onFloat={(id) => {
                  save({ active: id, float: { id, ...floatPlace } });
                  useUi.getState().closePanel();
                }}
                onSetup={() => openHub(1, "tabs")}
                onAgentAccess={() => openHub(3, "tabs")}
                onShutdown={(one) => void shutdown(one)}
              />
              {device ? (
                <DeviceView
                  key={device.id}
                  device={device}
                  onChanged={onChanged}
                  onGone={goneDevice}
                  onRestart={() => { setOverrides(new Map()); reload(); }}
                />
              ) : (
                <p className="dev-note">Choose a device.</p>
              )}
            </>
          ) : devices.length === 0 ? (
            <div className="dev-empty">
              <p className="dev-note">No devices are listed.</p>
              <div ref={emptyActionsRef} className="dev-empty-actions">
                <NativeButton size="sm" onClick={() => openHub(1, "empty-setup")}>Setup and tools…</NativeButton>
                <NativeButton size="sm" variant="ghost" disabled={busy} onClick={refresh}>Refresh</NativeButton>
              </div>
            </div>
          ) : (
            <>
              <p className="dev-note">Nothing is selected until a row is chosen.</p>
              <ul ref={listRef} className="dev-list" aria-label="Devices">
                {devices.map((one) => (
                  <li key={one.id}>
                    <button type="button" className="dev-row" disabled={busy} onClick={() => openDevice(one.id)}>
                      <DeviceRowContent device={one} />
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
        </>
      )}
      <span className="sr-only">{threadId ? `Devices for ${threadId}` : "Devices"}</span>
    </section>
  );
}
