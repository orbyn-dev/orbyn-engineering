import { ArrowLeft, ArrowRight, Clock, CloudOff, Crosshair, EyeOff, Hand, Lock, LockOpen, MoreHorizontal, Plus, RotateCw, X } from "lucide-react";
import "../../../styles/browser.css";
import { useEffect, useRef, useState, type MouseEvent, type RefObject } from "react";
import { changePreviewView, clearPreview, clearPreviewConsole, closePreview, listPreviewTabs, navigatePreview, openPreview, popOutPreview, previewRecordingEndpoint, reloadPreview, resizePreview, setPreviewControl, stepPreviewHistory, stopPreview } from "../api";
import type { PickedElement, PreviewTab } from "../../../api/types";
import { useCommand } from "../../../product/shell/shortcuts";
import { subscribeInterval } from "../../../lib/useNow";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { chipId } from "../../../product/composer/composerContext";
import { Button, IconButton } from "../../../ui/controls";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { NativeSelect } from "../../../ui/native";
import { Presence } from "../../../ui/Presence";
import { tabKeys } from "../../../ui/tabKeys";
import { SiteIcon } from "./SiteIcon";
import { AgentControlBanner } from "./AgentControlBanner";
import { BrowserRecording } from "./BrowserRecording";
import { PreviewRecordings } from "./previewRecording";
import { PageBridge } from "./PageBridge";
import { focusIfOwned, useBrowserPanels, useTabCloseFocus, useTabOpenFocus } from "./browserPanels";
import { inDesktopApp } from "../api";
import { LoadFailed, LoadingBar } from "./LoadState";
import { DEVICES, TAB_POLL_MS, VIEWPORT, addRecent, addressPlaceholder, isLocalUrl, resolveAddress, stepZoom } from "./browserModel";
import { PageView } from "./PageView";
import { ClearPreviewDialog, clearedName, type ClearKind } from "./ClearPreviewDialog";
import { StartView } from "./StartView";
import { deviceChoice, lockedPage, pageSize, type PageSize } from "./viewportResize";
import { DeviceSizeFields } from "./DeviceSizeFields";
import { BrowserConsole, ConsoleToggle, visibleConsoleEntries } from "./BrowserConsole";

/** The Browser tab's body when the device has no network and the page needs one. */
function OfflineNotice({ onRetry }: { onRetry(): void }) {
  return (
    <div className="browser-offline" role="status">
      <CloudOff size={16} aria-hidden />
      <b>You’re offline</b>
      <span>Pages that need the network will load when you’re back.</span>
      <Button small icon={<RotateCw size={14} aria-hidden />} onClick={onRetry}>
        Retry
      </Button>
    </div>
  );
}

/** Only the primary embedded view remembers its selected service tab across tool switches. */
type PreviewSelection = RefObject<{ threadId: string; id: string } | null>;

export function BrowserPanel({ threadId, selection, inPanelHost = false }: { threadId: string; selection?: PreviewSelection; inPanelHost?: boolean }) {
  const moved = useBrowserPanels((state) => state.moved[threadId]);
  const move = useBrowserPanels((state) => state.move);
  return (
    <div className="browser-panels">
      <section className="browser-view" aria-label="Browser panel">
        <BrowserView threadId={threadId} selection={selection} excludedTabId={moved} inPanelHost={inPanelHost} onMove={(id) => move(threadId, id)} />
      </section>
      {moved ? <section className="browser-view" aria-label="Second Browser panel">
        <BrowserView threadId={threadId} onlyTabId={moved} onMove={() => move(threadId, null)} />
      </section> : null}
    </div>
  );
}

export function BrowserView({ threadId, selection, onlyTabId, excludedTabId, onMove, detached = false, inPanelHost = false }: {
  threadId: string;
  selection?: PreviewSelection;
  onlyTabId?: string;
  excludedTabId?: string;
  onMove?(tabId: string): void;
  detached?: boolean;
  /** True when mounted inside PanelHost, which already provides the Browser tab header. */
  inPanelHost?: boolean;
}) {
  const chrome = useRef<HTMLDivElement>(null);
  const consoleToggleRef = useRef<HTMLButtonElement>(null);
  const ownsFocus = () => Boolean(chrome.current?.contains(document.activeElement)) ||
    (document.activeElement === document.body && (!onlyTabId || detached));
  const tabs = useAsync(`previews:${threadId}`, (signal) => listPreviewTabs(threadId, signal));
  const [activeId, setActiveId] = useState<string | null>(() => selection?.current?.threadId === threadId ? selection.current.id : null);
  const [draftTab, setDraftTab] = useState(false);
  const [address, setAddress] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [handBusy, setHandBusy] = useState(false);
  const [recordings] = useState(() => new PreviewRecordings());
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [picking, setPicking] = useState(false);
  const [lostTab, setLostTab] = useState<string | null>(null);
  const [isPrivate, setPrivate] = useState(false);
  const [profile, setProfile] = useState("");
  /** The device each tab is shown as, while the toolbar is open. */
  const [devices, setDevices] = useState<Record<string, string>>({});
  /** The size a handle has dragged or stepped the page to, before it is committed. */
  const [live, setLive] = useState<PageSize | null>(null);
  const [toolbar, setToolbar] = useState(false);
  /** The size at the moment the aspect ratio was locked. Not remembered: the toolbar closing puts it off. */
  const [lock, setLock] = useState<PageSize | null>(null);
  const [sizeProblem, setSizeProblem] = useState<string | null>(null);
  const [consoleOpen, setConsoleOpen] = useState(false);
  const [clearedConsoleIds, setClearedConsoleIds] = useState<Record<string, number>>({});
  const consoleClears = useRef(new Map<string, { confirmed: number; pending: Map<symbol, number> }>());
  /** What is being confirmed, with the tab the menu was opened for: a tab list change must not move it to another tab. */
  const [confirming, setConfirming] = useState<{ kind: ClearKind; tabId: string } | null>(null);
  const [clearing, setClearing] = useState(false);
  /** The clear in flight, read by a Try again from an older render. */
  const clearRunning = useRef(false);
  const recent = useUi((state) => state.recentUrls);
  const waiting = useUi((state) =>
    state.previewThreadId === null || state.previewThreadId === threadId ? state.previewRequest : null,
  );
  const searchEngine = useUi((state) => state.previewSearchEngine);
  const searchAddress = useUi((state) => state.previewSearchAddress);
  const setPrefs = useUi((state) => state.setPrefs);
  const pushToast = useUi((state) => state.pushToast);
  const reload = tabs.reload;
  const tabsRef = useRef(tabs.data);
  useEffect(() => {
    tabsRef.current = tabs.data;
  });
  useCommand("preview.focusUrl", () => {
    chrome.current?.querySelector<HTMLInputElement>("[data-preview-address]")?.focus();
  }, ownsFocus);
  const list = (tabs.data ?? []).filter((tab) => tab.id !== excludedTabId && (!onlyTabId || tab.id === onlyTabId));
  const active = draftTab ? null : (list.find((tab) => tab.id === activeId) ?? list[0] ?? null);
  const selectedId = active?.id;
  const openFocus = useTabOpenFocus(chrome, threadId, selectedId, active?.url ?? "", isPrivate, draftTab);
  useEffect(() => {
    if (selection && selectedId) selection.current = { threadId, id: selectedId };
  }, [selection, selectedId, threadId]);
  const consoleEntries = active ? visibleConsoleEntries(active.console, clearedConsoleIds[active.id] ?? 0) : [];
  const consoleErrorCount = consoleEntries.filter((entry) => entry.level === "error").length;
  const clearConsoleForActive = () => {
    if (!active) return;
    const tabId = active.id;
    const latestId = consoleEntries.at(-1)?.id ?? 0;
    const key = `${threadId}:${tabId}`;
    let state = consoleClears.current.get(key);
    if (!state) {
      state = { confirmed: 0, pending: new Map() };
      consoleClears.current.set(key, state);
    }
    const token = Symbol();
    const syncWatermark = () => {
      const next = Math.max(state.confirmed, ...state.pending.values());
      setClearedConsoleIds((all) => (all[tabId] === next ? all : { ...all, [tabId]: next }));
    };
    if (latestId > 0) {
      state.pending.set(token, latestId);
      syncWatermark();
    }
    void clearPreviewConsole(threadId, tabId).then(
      () => {
        state.pending.delete(token);
        state.confirmed = Math.max(state.confirmed, latestId);
        syncWatermark();
        reload();
      },
      (failure: unknown) => {
        state.pending.delete(token);
        syncWatermark();
        pushToast(`Couldn't clear console. ${toFailure(failure).message}`, "failed");
      },
    );
  };

  const remember = (url: string) => {
    setPrefs({ recentUrls: addRecent(useUi.getState().recentUrls, url) });
  };
  const act = async (work: () => Promise<unknown>, refused?: string): Promise<boolean> => {
    setError(null);
    setBusy(true);
    try {
      await work();
      reload();
      return true;
    } catch (failure) {
      setError(refused ? `${refused} ${toFailure(failure).message}` : toFailure(failure).message);
      return false;
    } finally {
      setBusy(false);
    }
  };
  // Take control and Give control back: one request at a time, so a quick second press sends nothing.
  const handing = useRef(false);
  const handOver = async (tabId: string, human: boolean) => {
    if (handing.current) return;
    handing.current = true;
    setHandBusy(true);
    try {
      await act(async () => {
        const updated = await setPreviewControl(threadId, tabId, human);
        if (updated && typeof updated === "object" && "id" in updated && "control" in updated && tabsRef.current) {
          tabs.setData(tabsRef.current.map((entry) => (entry.id === tabId ? updated : entry)));
        }
      }, human ? "Couldn’t take control." : "Couldn’t give control back.");
    } finally {
      handing.current = false;
      setHandBusy(false);
    }
  };
  const go = (raw: string) => {
    if (!active && onlyTabId) return;
    const url = resolveAddress(raw, searchEngine, searchAddress);
    setAddress(active?.private || isPrivate ? "" : url);
    if (!(active?.private ?? isPrivate)) remember(url);
    if (!active) openFocus.arm();
    void act(async () => {
      if (active) {
        await navigatePreview(threadId, active.id, url);
      } else {
        const how = { private: isPrivate, ...(profile ? { profile } : {}) };
        const made = await openPreview(threadId, { url, ...VIEWPORT, ...how });
        openFocus.confirm(made.id);
        setDraftTab(false);
        setActiveId(made.id);
        setPrivate(false);
      }
    }).then((ok) => { if (!ok) openFocus.clear(); });
  };
  const view = (change: { zoom?: number; appearance?: string; mobile?: boolean }) => {
    if (active) void act(() => changePreviewView(threadId, active.id, change));
  };
  const stopLoad = () => {
    if (active) void act(() => stopPreview(threadId, active.id));
  };
  const reloadPage = (hard: boolean) => {
    if (active) void act(() => reloadPreview(threadId, active.id, hard));
  };
  /** Clears after the person confirmed. A failure keeps the page as it is and offers Try again; a success reloads the page and says so; if only that reload fails, the toast says the clear worked and the page needs a manual reload. */
  const clear = async (kind: ClearKind, tabId: string) => {
    if (clearRunning.current) return;
    clearRunning.current = true;
    setClearing(true);
    try {
      await clearPreview(threadId, tabId, kind === "cookies" ? { cookies: true } : { cache: true });
      const reloaded = await reloadPreview(threadId, tabId, false).then(() => true, () => false);
      pushToast(reloaded ? `${clearedName(kind)} cleared · the page reloaded` : `${clearedName(kind)} cleared · reload the page to see it`, "done");
      reload();
    } catch (failure) {
      pushToast(`Couldn't clear ${kind}. ${toFailure(failure).message}`, "failed", { label: "Try again", run: () => void clear(kind, tabId) });
    } finally {
      clearRunning.current = false;
      setClearing(false);
      setConfirming(null);
    }
  };
  const chosen = active ? (devices[active.id] ?? "fit") : "fit";
  const size = { width: active?.width ?? 0, height: active?.height ?? 0 };
  // A resized page is no preset, so the select stops claiming one.
  const device = active ? deviceChoice(chosen, size, DEVICES) : "fit";
  /** What the toolbar reads out, which follows the handles while they move. */
  const shownSize = live ?? size;
  useEffect(() => {
    setLive(null);
  }, [active?.id, toolbar, device]);
  useEffect(() => {
    if (!toolbar) { setLock(null); setSizeProblem(null); }
  }, [toolbar]);
  useEffect(() => {
    setLock(null);
  }, [active?.id]);
  /** With the lock on, whichever number changed leads and the other keeps the ratio. */
  const keepRatio = (next: PageSize) => (lock ? lockedPage(size, next, lock) : next);
  /** One resize for a whole drag or run of key presses, then the tab list catches up. */
  const commitResize = (next: PageSize) => {
    if (!active) return;
    resizePreview(threadId, active.id, next).then(
      () => void reload().then(() => setLive(null)),
      (failure: unknown) => {
        // The page keeps the size it had.
        setLive(null);
        pushToast(`Couldn't resize the page. ${toFailure(failure).message}`);
      },
    );
  };
  /** Rotates the chosen preset, or the size a custom page has reached. */
  const rotate = () => {
    if (!active || device === "fit") return;
    if (lock) setLock({ width: lock.height, height: lock.width });
    if (device !== "custom") {
      setDevice(device, true);
      return;
    }
    setLive(null);
    void act(() => resizePreview(threadId, active.id, pageSize(active.height, active.width)));
  };
  const setDevice = (id: string, rotate = false) => {
    // Custom is what the select says about a size a handle already set.
    if (!active || id === "custom") return;
    const preset = DEVICES.find((entry) => entry.id === id);
    setDevices((all) => ({ ...all, [active.id]: id }));
    if (!preset?.size) {
      view({ mobile: false });
      return;
    }
    const next = rotate ? { width: active.height, height: active.width } : preset.size;
    void act(async () => {
      await resizePreview(threadId, active.id, next);
      await changePreviewView(threadId, active.id, { mobile: preset.phone });
    });
  };
  const openWaiting = useRef(go);
  useEffect(() => {
    openWaiting.current = go;
  });
  useEffect(() => {
    if (waiting === null || onlyTabId || !useUi.getState().consumePreview(threadId, waiting)) return;
    // An empty request only brings the panel forward, for a tab already made.
    if (typeof waiting === "object") {
      setActiveId(waiting.tabId);
      setDraftTab(false);
      reload();
    } else if (waiting) openWaiting.current(waiting);
    else reload();
  }, [waiting, reload, onlyTabId, threadId]);
  const onPicked = (picked: PickedElement) => {
    useComposerChips.getState().add(threadId, {
      id: chipId(),
      kind: "annotation",
      url: active?.url ?? "",
      selector: picked.selector,
      text: picked.text,
      html: picked.html,
    });
    useUi.getState().pushToast("Element added to your message");
    setPicking(false);
  };
  const moreItems = (tab: PreviewTab): MenuItem[] => [
    { label: "Hard reload", onSelect: () => reloadPage(true) },
    { label: "Zoom in", disabled: stepZoom(tab.zoom, true) === tab.zoom, onSelect: () => view({ zoom: stepZoom(tab.zoom, true) }) },
    { label: "Zoom out", disabled: stepZoom(tab.zoom, false) === tab.zoom, onSelect: () => view({ zoom: stepZoom(tab.zoom, false) }) },
    { label: "Actual size", disabled: tab.zoom === 1, onSelect: () => view({ zoom: 1 }) },
    {
      label: "Appearance",
      separatorBefore: true,
      children: [
        { label: "System", selected: tab.appearance === "system", onSelect: () => view({ appearance: "system" }) },
        { label: "Light", selected: tab.appearance === "light", onSelect: () => view({ appearance: "light" }) },
        { label: "Dark", selected: tab.appearance === "dark", onSelect: () => view({ appearance: "dark" }) },
      ],
    },
    { label: toolbar ? "Hide device toolbar" : "Show device toolbar", separatorBefore: true, onSelect: () => setToolbar(!toolbar) },
    ...(onMove ? [{ label: onlyTabId ? "Move to Browser panel" : "Move to another panel", onSelect: () => onMove(tab.id) }] : []),
    { label: "Open in separate window", disabled: !inDesktopApp(), onSelect: () => void act(() => popOutPreview(threadId, tab.id)) },
    { label: "Clear cookies", separatorBefore: true, destructive: true, onSelect: () => setConfirming({ kind: "cookies", tabId: tab.id }) },
    { label: "Clear cache", destructive: true, onSelect: () => setConfirming({ kind: "cache", tabId: tab.id }) },
  ];
  const step = (back: boolean) => {
    if (!active) return;
    void act(() => stepPreviewHistory(threadId, active.id, back));
  };
  // A link clicked in the page moves the tab with nobody telling this side.
  const watching = active !== null || Boolean(onlyTabId);
  useEffect(() => {
    if (!watching) return;
    return subscribeInterval(TAB_POLL_MS, reload);
  }, [watching, reload]);
  const shown = active?.url ?? "";
  useCommand("preview.refresh", () => {
    if (!shown) return false;
    go(shown);
  }, ownsFocus);
  // Keys can outrun the tab list, so each press steps from the last one sent.
  const sentZoom = useRef<number | null>(null);
  const shownZoom = active?.zoom;
  useEffect(() => {
    if (shownZoom === sentZoom.current) sentZoom.current = null;
  }, [shownZoom]);
  const zoomTo = (zoom: (from: number) => number) => {
    if (!active) return false;
    sentZoom.current = zoom(sentZoom.current ?? active.zoom);
    view({ zoom: sentZoom.current });
  };
  useCommand("preview.zoomIn", () => zoomTo((from) => stepZoom(from, true)), ownsFocus);
  useCommand("preview.zoomOut", () => zoomTo((from) => stepZoom(from, false)), ownsFocus);
  useCommand("preview.resetZoom", () => zoomTo(() => 1), ownsFocus);
  const human = active?.control === "human";
  // Offline, a page on this machine still opens; anything else waits for the network. Sending to
  // the thread needs the Orbyn service, so while it is away Pick element is off and says why.
  const connection = useConnectionKind();
  const waitsForNetwork = connection === "offline" && !(active && isLocalUrl(active.url));
  const serviceAway = connection === "service-down";
  const disconnected = serviceAway || active?.id === lostTab || !!active?.crashed;
  const bannerOwnsControl = active?.agent_control === "paused" || (active?.agent_control === "active" && !human);
  useEffect(() => {
    setPicking(false);
    setConsoleOpen(false);
    setMenu(null);
  }, [selectedId, threadId]);
  useEffect(() => { if (disconnected) setPicking(false); }, [disconnected]);
  const retryNetwork = () => {
    useConnection.getState().setOffline(navigator.onLine === false);
    reload();
  };

  const hideRedundantTabs = inPanelHost && !onlyTabId && list.length <= 1 && !draftTab;
  const tabStopId = active?.id ?? list[0]?.id;
  const closeTab = useTabCloseFocus(chrome, threadId, list, hideRedundantTabs, selectedId, (tabId) => act(() => closePreview(threadId, tabId)));
  const startNewTab = (priv: boolean) => {
    openFocus.clear();
    focusIfOwned(
      chrome,
      () => { setAddress(""); setProfile(""); setPrivate(priv); setDraftTab(true); },
      () => chrome.current?.querySelector<HTMLInputElement>("[data-preview-address]"),
    );
  };

  return (
    <div ref={chrome} className="browser-panel" data-panel-host={inPanelHost ? "true" : undefined}>
      {(waitsForNetwork && list.length === 0) || hideRedundantTabs ? null : <div className="browser-tabs" role="tablist" aria-label="Browser tabs" onKeyDown={(event) => tabKeys(event, (index) => { const target = list[index]; if (!target) return; setDraftTab(false); setPrivate(false); setActiveId(target.id); })}>
        {list.map((tab) => {
          const tabName = tab.title || tab.url.replace(/^https?:\/\//, "") || "New tab";
          return <span key={tab.id} className="surface-tab" data-selected={tab.id === active?.id || undefined}>
            <button type="button" role="tab" data-tab-id={tab.id} tabIndex={tab.id === tabStopId ? 0 : -1} aria-selected={tab.id === active?.id} onClick={() => { setDraftTab(false); setPrivate(false); setActiveId(tab.id); }}>
              <SiteIcon tab={tab} />
              {tabName}
            </button>
            <IconButton label={`Close ${tabName}`} onClick={() => closeTab(tab.id)}><X size={12} aria-hidden /></IconButton>
          </span>;
        })}
        {!onlyTabId ? <><IconButton label="New tab" onClick={() => startNewTab(false)}>
          <Plus size={14} aria-hidden />
        </IconButton>
        <IconButton label="New private tab" onClick={() => startNewTab(true)}>
          <EyeOff size={14} aria-hidden />
        </IconButton></> : null}
        {onlyTabId && onMove ? <IconButton label="Close second Browser panel" onClick={() => onMove(onlyTabId)}><X size={14} aria-hidden /></IconButton> : null}
      </div>}
      {waitsForNetwork ? <OfflineNotice onRetry={retryNetwork} /> : <>
      <div className="browser-bar">
        <IconButton label="Page back" disabled={!active?.can_go_back} onClick={() => step(true)}>
          <ArrowLeft size={14} aria-hidden />
        </IconButton>
        <IconButton label="Page forward" disabled={!active?.can_go_forward} onClick={() => step(false)}>
          <ArrowRight size={14} aria-hidden />
        </IconButton>
        <IconButton label="Reload" disabled={!active} onClick={() => go(shown)}>
          <RotateCw size={14} aria-hidden />
        </IconButton>
        <input
          key={JSON.stringify([threadId, selectedId, shown, isPrivate])}
          autoComplete="off"
          data-preview-address
          list={`browser-history-${onlyTabId ?? "main"}`}
          aria-label="Search or enter URL"
          placeholder={addressPlaceholder(searchEngine)}
          disabled={Boolean(onlyTabId) && !active}
          defaultValue={shown || address}
          onKeyDown={(event) => {
            if (!event.nativeEvent.isComposing && event.key === "Enter" && event.currentTarget.value.trim()) go(event.currentTarget.value);
          }}
        />
        <datalist id={`browser-history-${onlyTabId ?? "main"}`}>
          {!(active?.private ?? isPrivate) && recent.map((url) => (
            <option key={url} value={url} />
          ))}
        </datalist>
        {hideRedundantTabs && active ? (
          <IconButton label="New tab" onClick={() => startNewTab(false)}>
            <Plus size={14} aria-hidden />
          </IconButton>
        ) : null}
        {hideRedundantTabs ? (
          <IconButton label="New private tab" pressed={isPrivate && !active} onClick={() => startNewTab(true)}>
            <EyeOff size={14} aria-hidden />
          </IconButton>
        ) : null}
        {active ? (
          <>
            {!detached ? <IconButton label={disconnected ? "Pick element, unavailable" : "Pick an element"} pressed={picking && !disconnected} disabled={disconnected} onClick={() => setPicking(!picking)}>
              <Crosshair size={14} aria-hidden />
            </IconButton> : null}
            {!bannerOwnsControl && <IconButton
              label={human ? "Give control back" : "Take control"}
              pressed={human}
              disabled={handBusy || disconnected}
              onClick={() => void handOver(active.id, !human)}
            >
              <Hand size={14} aria-hidden />
            </IconButton>}
            <ConsoleToggle buttonRef={consoleToggleRef} open={consoleOpen} errorCount={consoleErrorCount} onToggle={() => setConsoleOpen((open) => !open)} />
            <IconButton
              label="More page actions"
              onClick={(event: MouseEvent<HTMLButtonElement>) => {
                const box = event.currentTarget.getBoundingClientRect();
                setMenu({ x: box.right - 180, y: box.bottom + 4 });
              }}
            >
              <MoreHorizontal size={14} aria-hidden />
            </IconButton>
          </>
        ) : null}
      </div>
      {active ? <BrowserRecording key={`${threadId}:${active.id}`} tab={active}
        unavailable={disconnected} endpoint={previewRecordingEndpoint(threadId, active.id)} actions={recordings} refresh={async () => {
          // Recording writes need a rejecting read; useAsync.reload intentionally
          // consumes read errors for the general panel polling flow.
          const fresh = await listPreviewTabs(threadId, undefined, true);
          const target = fresh.find((tab) => tab.id === active.id);
          if (!target) throw new Error("The recorded tab closed before its status could be read.");
          if (recordings.owns(previewRecordingEndpoint(threadId, active.id))) tabs.setData(fresh);
          return target;
        }} /> : null}
      <Presence>{menu && active ? <Menu x={menu.x} y={menu.y} label="Page actions" items={moreItems(active)} onClose={() => setMenu(null)} /> : null}</Presence>
      {toolbar && active ? (
        <div className="browser-devices" role="toolbar" aria-label="Device toolbar">
          <NativeSelect
            ariaLabel="Device"
            value={device}
            options={[
              ...DEVICES.map((entry) => ({ value: entry.id, label: entry.label })),
              ...(device === "custom" ? [{ value: "custom", label: "Custom" }] : []),
            ]}
            onChange={setDevice}
          />
          <span className="browser-devices-sizes">
            <DeviceSizeFields disabled={device === "fit"} size={shownSize} onCommit={(next) => commitResize(keepRatio(next))} onProblem={setSizeProblem} />
            <IconButton label="Lock aspect ratio" pressed={lock !== null} disabled={device === "fit"} onClick={() => setLock(lock ? null : { ...size })}>
              {lock ? <Lock size={14} aria-hidden /> : <LockOpen size={14} aria-hidden />}
            </IconButton>
            <IconButton label="Rotate" disabled={device === "fit"} onClick={rotate}>
              <RotateCw size={14} aria-hidden />
            </IconButton>
          </span>
        </div>
      ) : null}
      {toolbar && active && sizeProblem ? (
        <p className="field-error browser-devices-problem" role="alert">{sizeProblem}</p>
      ) : null}
      {serviceAway && active ? (
        <p className="conn-banner conn-panel-banner" role="status">
          <Clock size={13} aria-hidden />
          <span>Sending to the thread is paused while the service is away.</span>
        </p>
      ) : null}
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
      {confirming && list.some((one) => one.id === confirming.tabId) ? <ClearPreviewDialog kind={confirming.kind} busy={clearing} onCancel={() => setConfirming(null)} onConfirm={() => void clear(confirming.kind, confirming.tabId)} /> : null}
      {active ? (
        <AgentControlBanner
          tab={active}
          busy={handBusy}
          disabled={disconnected || (busy && !handBusy)}
          onTakeOver={() => void handOver(active.id, true)}
          onHandBack={() => void handOver(active.id, false)}
        />
      ) : null}
      {active && !disconnected ? <PageBridge key={`bridge:${JSON.stringify([threadId, active.id])}`} threadId={threadId} tab={active} onChanged={reload} /> : null}
      {active ? <LoadingBar tab={active} onStop={stopLoad} /> : null}
      {active?.load === "failed" && active.load_error ? (
        <LoadFailed tab={active} onReload={go} />
      ) : active ? (
        <PageView
          key={JSON.stringify([threadId, active.id])}
          unavailable={serviceAway}
          onLost={lost => setLostTab(lost ? active.id : null)}
          threadId={threadId}
          tab={active}
          fitted={!detached && device === "fit"}
          picking={picking && !disconnected}
          resize={device === "fit" && !detached ? null : { live, handles: device !== "fit", onPreview: (next) => setLive(next && keepRatio(next)), onCommit: (next) => commitResize(keepRatio(next)) }}
          onPicked={onPicked}
        />
      ) : busy ? (
        <p className="browser-note" role="status">
          Connecting...
        </p>
      ) : onlyTabId ? (
        <p className="browser-note" role="status">{tabs.status === "loading" ? "Connecting..." : "This preview tab is closed."}</p>
      ) : (
        <StartView threadId={threadId} onOpen={go} profile={profile} setProfile={setProfile} isPrivate={isPrivate} />
      )}
      {active && !toolbar && device !== "fit" ? (
        <button type="button" className="browser-size-pill" onClick={() => focusIfOwned(chrome, () => setToolbar(true), () => chrome.current?.querySelector<HTMLElement>(".browser-devices select, .browser-devices button, .browser-devices input"))}>
          {`${size.width} by ${size.height}`}<span> · Show device toolbar</span>
        </button>
      ) : null}
      {active && consoleOpen ? (
        <BrowserConsole
          threadId={threadId}
          tab={active}
          entries={consoleEntries}
          onClear={clearConsoleForActive}
          onClose={() => focusIfOwned(chrome, () => setConsoleOpen(false), () => consoleToggleRef.current)}
        />
      ) : null}
      </>}
    </div>
  );
}
