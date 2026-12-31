import { ChevronLeft, ChevronRight, Minimize2, PanelLeft, Search } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api/client";
import { bridge } from "../api/bridge";
import { inDesktopApp, onShellChange, readShellStatus } from "../api/shell";
// eslint-disable-next-line architecture/boundaries -- direct subpath avoids pulling AccountSection/SignUp into initial boot
import { SyncTitleButton, useSignedInAccount } from "../features/account/SyncLine";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy ide workspace into initial boot
import { IdeModeSwitch } from "../features/ide/IdeModeSwitch";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy ide workspace into initial boot
import { useIdeMode } from "../features/ide/ideModeStore";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy ide workspace into initial boot
import { CodeTopBar } from "../features/ide/chrome/CodeTopBar";
// eslint-disable-next-line architecture/boundaries -- shell subpath avoids pulling the full workspace barrel into initial boot
import { EnvironmentIdentity } from "../features/workspace/app-chrome/EnvironmentIdentity";
// eslint-disable-next-line architecture/boundaries -- shell subpath avoids pulling the full workspace barrel into initial boot
import { attentionRank } from "../features/workspace/sidebar/groups";
import { clientPlatform, isMacClient } from "../lib/platform";
import { useAsync } from "../lib/useAsync";
import { commandShortcut, formatShortcut, useCommand } from "../product/shell/shortcuts";
import { toggleSidebarDrawer } from "../product/shell/sidebarDrawer";
import { useMediaQuery, type LayoutWidth } from "../lib/useLayout";
import { useUi } from "../product/state/ui";
import { useWaitingThreadIds } from "../product/state/waitingThreads";
import { useWorkspace } from "../product/state/workspace";
import { useFocusView } from "../product/shell/focusView";
import { useNavHistory } from "./navHistory";
import { attachBarDrag } from "./barDrag";
import { WindowControls } from "./WindowControls";
import { WindowMenu } from "./WindowMenu";
import { setCodeMenuState } from "./windowControlsApi";
import { viewportBounds } from "../ui/usePopover";

const INTERACTIVE =
  "a,button,input,select,textarea,summary,label,.window-controls,[role=button],[role=tab],[role=menuitem],[contenteditable=true],[tabindex]:not([tabindex='-1'])";

/**
 * The whole top strip drags the window, but the bar floats over the page, so its own box
 * would swallow clicks on the page's buttons beneath. The drag layer therefore takes the
 * pointer only while nothing interactive is under it.
 */
function useDragStrip(layer: React.RefObject<HTMLDivElement | null>, enabled: boolean, keepHot = false) {
  useEffect(() => {
    if (!enabled) {
      const node = layer.current;
      if (node) {
        if (keepHot) node.setAttribute("data-hot", "");
        else node.removeAttribute("data-hot");
        if (node.title !== "") node.title = "";
      }
      return;
    }
    const clearHot = (node: HTMLDivElement) => {
      if (node.hasAttribute("data-hot")) node.removeAttribute("data-hot");
      if (node.title !== "") node.title = "";
    };
    const onMove = (event: PointerEvent) => {
      const node = layer.current;
      if (!node) return;
      if (event.buttons) {
        clearHot(node);
        return;
      }
      const strip = node.getBoundingClientRect();
      if (
        strip.width <= 0 ||
        strip.height <= 0 ||
        event.clientX < strip.left ||
        event.clientX > strip.right ||
        event.clientY < strip.top ||
        event.clientY > strip.bottom
      ) {
        clearHot(node);
        return;
      }
      const under = document.elementsFromPoint?.(event.clientX, event.clientY).find((element) => element !== node);
      if (under?.closest(INTERACTIVE) && !node.contains(under)) node.removeAttribute("data-hot");
      else node.setAttribute("data-hot", "");
      // The layer takes the pointer over a page heading, so it carries that heading's tooltip (a long title is cut).
      node.title = (!node.contains(under ?? null) && under?.closest("[title]")?.getAttribute("title")) || "";
    };
    document.addEventListener("pointermove", onMove, { passive: true });
    return () => document.removeEventListener("pointermove", onMove);
  }, [layer, enabled, keepHot]);
}

/**
 * Publishes the width the bar's right end takes (the environment pill, the ledger's waiting count, and on Windows
 * the Menu button and the window controls) as `--bar-end-w`, so a page header's own right-hand actions stop short
 * of it instead of sitting under it.
 */
function useBarEndWidth(node: React.RefObject<HTMLSpanElement | null>) {
  useEffect(() => {
    const element = node.current;
    if (!element) return;
    const root = document.documentElement;
    const publish = () => {
      const { scale } = viewportBounds();
      const width = element.children.length > 0 ? Math.ceil(element.getBoundingClientRect().width / scale) : 0;
      const next = `${width}px`;
      if (root.style.getPropertyValue("--bar-end-w") === next) return;
      root.style.setProperty("--bar-end-w", next);
    };
    publish();
    const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(publish);
    watch?.observe(element);
    const mutations = new MutationObserver(publish);
    mutations.observe(element, { childList: true, subtree: true });
    let lastZoom = root.style.getPropertyValue("zoom");
    const rootMutations = new MutationObserver(() => {
      const zoom = root.style.getPropertyValue("zoom");
      if (zoom === lastZoom) return;
      lastZoom = zoom;
      publish();
    });
    rootMutations.observe(root, { attributes: true, attributeFilter: ["style"] });
    return () => {
      watch?.disconnect();
      mutations.disconnect();
      rootMutations.disconnect();
      root.style.removeProperty("--bar-end-w");
    };
  }, [node]);
}

/** The integrated bar for this window's frame: macOS traffic lights, Windows controls, or the native frame. */
export function useWindowFrame(): "lights" | "controls" | null {
  const [attached, setAttached] = useState(inDesktopApp());
  const info = useAsync("environment-identity", (signal) => api.info(signal));
  useEffect(() => {
    let live = true;
    // A shell-changed event reads past any read in flight: that answer may hold the older facts.
    const read = (fresh = false) => void readShellStatus(undefined, fresh).then(() => live && setAttached(inDesktopApp()), () => undefined);
    read();
    const stop = onShellChange(() => read(true));
    return () => {
      live = false;
      stop();
    };
  }, []);
  const desktop = attached || typeof bridge()?.invoke === "function";
  if (!desktop) return null;
  const platform = info.data?.platform ?? (isMacClient() ? "macos" : /win/i.test(clientPlatform()) ? "windows" : undefined);
  if (platform === "macos") return "lights";
  if (platform === "windows") return "controls";
  return null;
}

/** Minimal 44px draggable window chrome during boot screens (loading, sign-in, offline). */
export function BootWindowChrome() {
  const frame = useWindowFrame();
  const dragLayer = useRef<HTMLDivElement>(null);
  useEffect(() => (frame && dragLayer.current ? attachBarDrag(dragLayer.current) : undefined), [frame]);
  useEffect(() => {
    if (!frame) return undefined;
    const root = document.documentElement;
    root.classList.add("window-translucent");
    root.dataset.platform = frame === "lights" ? "macos" : "windows";
    if (frame === "controls") root.dataset.windowFrame = "windows";
    return () => {
      root.classList.remove("window-translucent");
      delete root.dataset.platform;
      if (frame === "controls") delete root.dataset.windowFrame;
    };
  }, [frame]);
  if (!frame) return null;
  return (
    <header
      className="titlebar boot-titlebar"
      aria-label="Window bar"
      data-lights={frame === "lights" || undefined}
      data-frame={frame === "controls" ? "windows" : undefined}
    >
      <div ref={dragLayer} className="titlebar-drag" data-hot="" aria-hidden />
      {frame === "controls" ? <span className="titlebar-end"><WindowControls /></span> : null}
    </header>
  );
}

/** Threads waiting on the person: an approval, a question or a limit. */
function useWaitingCount(enabled: boolean): number {
  const waiting = useWaitingThreadIds();
  return useWorkspace((state) => {
    if (!enabled) return 0;
    let count = 0;
    for (const thread of Object.values(state.threads)) {
      if (
        !thread.lifecycle?.archived_at &&
        !thread.lifecycle?.settled_at &&
        thread.lifecycle?.relation !== "side" &&
        thread.lifecycle?.relation !== "side_chat" &&
        attentionRank(thread, waiting.has(thread.id)) === 0
      ) {
        count += 1;
      }
    }
    return count;
  });
}

/** The window's top line: the brand, the page it is on and page-level status. */
export function TitleBar({ layout, navShown, drawerNav, drawerOpen = false, code = false, settings = false }: { layout: LayoutWidth; navShown: boolean; drawerNav?: boolean; drawerOpen?: boolean; code?: boolean; settings?: boolean }) {
  const phone = layout === "phone";
  const small = layout === "small";
  const useDrawer = drawerNav ?? (small || phone);
  const settingsWide = useMediaQuery("(min-width: 768px)");
  const narrowIde = useMediaQuery("(max-width: 720px)");
  const frame = useWindowFrame();
  const lights = frame === "lights";
  const controls = frame === "controls";
  const focusView = useFocusView();
  const toggleSidebar = useUi((state) => state.toggleSidebar);
  const setPalette = useUi((state) => state.setPalette);
  const ledger = useUi((state) => state.workspaceLayout === "ledger");
  const waiting = useWaitingCount(!code && ledger);
  const hasVisibleProjects = useWorkspace((state) => {
    const library = state.managed.data?.library?.path;
    const projects = state.projects.data;
    return projects !== null && projects.some((project) => !project.library && project.path !== library && !project.scratch);
  });
  const showModeSwitch = !settings && (code || hasVisibleProjects);
  const account = useSignedInAccount();
  // The person's keys, so a tooltip shows the chord a command really answers to.
  const keymap = useAsync("keybindings", (signal) => api.keybindings(signal), { keep: true });
  const reloadKeymap = keymap.reload;
  useCommand("keybindings.reload", () => void reloadKeymap());

  // What the shell puts on screen, so the button and its label never disagree with the sidebar.
  const shown = navShown;
  // Folding the sidebar away must not strand focus on a row that no longer exists; a docked sidebar
  // keeps its rows mounted, so focus can also be left inside one of them.
  const wasShown = useRef(shown);
  useEffect(() => {
    const active = document.activeElement;
    const stranded =
      !active || active === document.body || (active instanceof Element && active.closest(".sidebar, .settings-side") !== null);
    if (wasShown.current && !shown && stranded) {
      document.querySelector<HTMLElement>("[data-sidebar-toggle]")?.focus();
    }
    wasShown.current = shown;
  }, [shown]);

  const trail = useNavHistory();
  const dragLayer = useRef<HTMLDivElement>(null);
  useDragStrip(dragLayer, Boolean(frame && !code), Boolean(frame && code));
  // The integrated bar drags the window where the system bar is gone: macOS traffic lights and Windows controls.
  useEffect(() => (frame && dragLayer.current ? attachBarDrag(dragLayer.current) : undefined), [frame]);
  // Native desktop windows apply macOS Effect::Sidebar vibrancy or Windows Mica/Acrylic behind the webview.
  useEffect(() => {
    if (!frame) return undefined;
    const root = document.documentElement;
    root.classList.add("window-translucent");
    root.dataset.platform = frame === "lights" ? "macos" : "windows";
    if (controls) root.dataset.windowFrame = "windows";
    return () => {
      root.classList.remove("window-translucent");
      delete root.dataset.platform;
      if (controls) delete root.dataset.windowFrame;
    };
  }, [frame, controls]);
  useLayoutEffect(() => {
    if (!code) return undefined;
    useIdeMode.getState().setTopBarHosted(true);
    return () => {
      useIdeMode.getState().setTopBarHosted(false);
    };
  }, [code]);
  const codeMenuSynced = useRef(false);
  useEffect(() => {
    setCodeMenuState(code);
    codeMenuSynced.current = code;
  }, [code]);
  useEffect(() => () => {
    if (codeMenuSynced.current) setCodeMenuState(false);
  }, []);
  const end = useRef<HTMLSpanElement>(null);
  useBarEndWidth(end);
  const toggleNavigation = () => {
    if (settings) {
      if (!settingsWide) return;
      toggleSidebar();
      return;
    }
    if (focusView.active) {
      focusView.leave();
      if (!phone && !useDrawer && !useUi.getState().sidebarCollapsed) return;
    }
    if (useDrawer) toggleSidebarDrawer();
    else toggleSidebar();
  };
  const sidebarLabel = shown ? "Hide sidebar" : "Show sidebar";
  // A command the saved keys do not name keeps its built-in key; one they remove has none, so its title says no key.
  const titled = (label: string, command: string, builtIn: string) => {
    const rules = keymap.data?.rules;
    const key = rules?.some((rule) => rule.command === command) ? commandShortcut(rules, command) : builtIn;
    return key ? `${label} (${formatShortcut(key)})` : label;
  };
  const sidebarTitle = titled(sidebarLabel, "sidebar.toggle", "mod+b");
  const backTitle = titled("Back", "navigation.back", "mod+[");
  const forwardTitle = titled("Forward", "navigation.forward", "mod+]");

  // One 44px bar in every layout: in Chat it floats over the page header (except on phone); in Code it owns the
  // single unified row across macOS, Windows, Linux and browsers so chrome never stacks or clips window controls.
  const row = phone || code;
  return (
    <header className="titlebar"
      aria-label="Window bar"
      data-nav={(settings ? shown : shown && !useDrawer) ? "shown" : "hidden"}
      data-bar={row ? "row" : "float"}
      data-code={code ? "true" : undefined}
      data-lights={lights || undefined}
      data-focus={focusView.active || undefined}
      data-frame={controls ? "windows" : undefined}
    >
      <div ref={dragLayer} className="titlebar-drag" data-hot={code && frame ? "" : undefined} aria-hidden />
      {lights ? <span className="titlebar-lights" aria-hidden /> : null}
      {!code && (!settings || settingsWide) ? (
        <>
          <button type="button" className="tbi" aria-label={sidebarLabel} title={sidebarTitle}
            aria-expanded={shown} data-sidebar-toggle
            onClick={toggleNavigation}>
            <PanelLeft size={16} aria-hidden />
          </button>
        </>
      ) : null}
      {!code && focusView.active ? (
        <button type="button" className="focus-exit" onClick={() => {
          focusView.leave();
          requestAnimationFrame(() => {
            if (document.activeElement !== document.body) return;
            document.querySelector<HTMLElement>(".composer-field textarea")?.focus({ preventScroll: true });
          });
        }}>
          <Minimize2 size={14} aria-hidden />
          Exit Focus
        </button>
      ) : null}
      {!code && (small || phone) && !(useDrawer && shown && !settings) ? (
        <button type="button" className="tbi" aria-label="Search chats" title="Search chats" inert={drawerOpen} onClick={() => setPalette("root")}>
          <Search size={16} aria-hidden />
        </button>
      ) : null}
      {!code && !phone ? <>
      <button type="button" className="tbi" aria-label="Back" title={backTitle} aria-disabled={!trail.back} data-dim={!trail.back || undefined} inert={drawerOpen} onClick={() => trail.back && window.history.back()}>
        <ChevronLeft size={16} aria-hidden />
      </button>
      <button type="button" className="tbi" aria-label="Forward" title={forwardTitle} aria-disabled={!trail.forward} data-dim={!trail.forward || undefined} inert={drawerOpen} onClick={() => trail.forward && window.history.forward()}>
        <ChevronRight size={16} aria-hidden />
      </button>
      </> : null}
      {code ? <CodeTopBar layout={layout} narrow={narrowIde} /> : null}
      <span ref={end} className="titlebar-end" inert={drawerOpen}>
        {account && (small || phone) ? <SyncTitleButton view={account.view} reload={account.reload} /> : null}
        <EnvironmentIdentity />
        {!code && ledger && waiting > 0 ? (
          <span className="titlebar-waiting" role="status">
            <span className="status-dot" aria-hidden />
            {waiting} waiting on you
          </span>
        ) : null}
        {showModeSwitch ? <IdeModeSwitch /> : null}
        {controls ? <WindowMenu code={code} settings={settings} /> : null}
        {controls ? <WindowControls /> : null}
      </span>
    </header>
  );
}
