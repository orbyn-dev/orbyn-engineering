import { ChevronLeft, ChevronRight, Minimize2, PanelLeft, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/client";
import { inDesktopApp, onShellChange, readShellStatus } from "../api/shell";
import { SyncTitleButton, useSignedInAccount } from "../features/account";
import { IdeModeSwitch, useIdeMode } from "../features/ide";
import { attentionRank, EnvironmentIdentity } from "../features/workspace";
import { useAsync } from "../lib/useAsync";
import { commandShortcut, formatShortcut, useCommand } from "../product/shell/shortcuts";
import { togglePhoneSidebar, toggleSidebarDrawer } from "../product/shell/sidebarDrawer";
import { useMediaQuery, type LayoutWidth } from "../lib/useLayout";
import { useUi } from "../product/state/ui";
import { Logo } from "../product/ui/Logo";
import { useWaitingThreadIds } from "../product/state/waitingThreads";
import { useWorkspace } from "../product/state/workspace";
import { useFocusView } from "../product/shell/focusView";
import { goBack, goForward, useNavHistory } from "./navHistory";
import { attachBarDrag } from "./barDrag";
import { WindowControls } from "./WindowControls";
import { WindowMenu } from "./WindowMenu";

const INTERACTIVE =
  "a,button,input,select,textarea,summary,label,.window-controls,[role=button],[role=tab],[role=menuitem],[contenteditable=true],[tabindex]:not([tabindex='-1'])";

/**
 * The whole top strip drags the window, but the bar floats over the page, so its own box
 * would swallow clicks on the page's buttons beneath. The drag layer therefore takes the
 * pointer only while nothing interactive is under it.
 */
function useDragStrip(layer: React.RefObject<HTMLDivElement | null>, enabled: boolean) {
  useEffect(() => {
    if (!enabled) { layer.current?.removeAttribute("data-hot"); return; }
    const onMove = (event: PointerEvent) => {
      const node = layer.current;
      if (!node) return;
      const strip = node.getBoundingClientRect();
      if (event.buttons || event.clientY < strip.top || event.clientY > strip.bottom) {
        node.removeAttribute("data-hot");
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
  }, [layer, enabled]);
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
    const publish = () => root.style.setProperty("--bar-end-w", `${element.children.length > 0 ? Math.ceil(element.getBoundingClientRect().width) : 0}px`);
    publish();
    const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(publish);
    watch?.observe(element);
    const mutations = new MutationObserver(publish);
    mutations.observe(element, { childList: true, subtree: true });
    return () => {
      watch?.disconnect();
      mutations.disconnect();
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
  if (!attached) return null;
  if (info.data?.platform === "macos") return "lights";
  if (info.data?.platform === "windows") return "controls";
  return null;
}

/** Threads waiting on the person: an approval, a question or a limit. */
function useWaitingCount(): number {
  const threads = useWorkspace((state) => state.threads);
  const waiting = useWaitingThreadIds();
  return useMemo(
    () =>
      Object.values(threads).filter(
        (thread) =>
          !thread.lifecycle?.archived_at &&
          !thread.lifecycle?.settled_at &&
          thread.lifecycle?.relation !== "side" &&
          attentionRank(thread, waiting.has(thread.id)) === 0,
      ).length,
    [threads, waiting],
  );
}

/** The window's top line: the brand, the page it is on and page-level status. */
export function TitleBar({ layout, navShown, drawerNav, code = false, settings = false }: { layout: LayoutWidth; navShown: boolean; drawerNav?: boolean; code?: boolean; settings?: boolean }) {
  const projectName = useIdeMode((state) => state.projectName);
  const phone = layout === "phone";
  const small = layout === "small";
  const useDrawer = drawerNav ?? small;
  const settingsWide = useMediaQuery("(min-width: 641px)");
  const frame = useWindowFrame();
  const lights = frame === "lights";
  const controls = frame === "controls";
  const focusView = useFocusView();
  const toggleSidebar = useUi((state) => state.toggleSidebar);
  const setPalette = useUi((state) => state.setPalette);
  const ledger = useUi((state) => state.workspaceLayout === "ledger");
  const waiting = useWaitingCount();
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
  useDragStrip(dragLayer, !!frame);
  // The integrated bar drags the window where the system bar is gone: macOS traffic lights and Windows controls.
  useEffect(() => (frame && dragLayer.current ? attachBarDrag(dragLayer.current) : undefined), [frame]);
  // Windows draws a 40 px bar of its own above the sidebar and the page: the root says so, and styles/windowFrame.css follows it.
  useEffect(() => {
    if (!controls) return undefined;
    const root = document.documentElement;
    root.dataset.windowFrame = "windows";
    return () => { delete root.dataset.windowFrame; };
  }, [controls]);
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
    if (phone) togglePhoneSidebar(false);
    else if (useDrawer) toggleSidebarDrawer();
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

  // One 44px bar in every layout (the v60 frames): it floats over the top of the page, where the page's own header
  // carries the title, chips and actions on the same centre line, with the sidebar shown or not. Only the phone,
  // whose sidebar has the page to itself, gives the bar a row of its own, and it holds the buttons alone.
  const row = phone || (code && !controls);
  return (
    <header className="titlebar"
      aria-label="Window bar"
      data-nav={(settings ? shown : shown && !useDrawer) ? "shown" : "hidden"}
      data-bar={row ? "row" : "float"}
      data-lights={lights || undefined}
      data-focus={focusView.active || undefined}
      data-frame={controls ? "windows" : undefined}
    >
      <div ref={dragLayer} className="titlebar-drag" aria-hidden />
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
      {!code && (small || phone) ? (
        <button type="button" className="tbi" aria-label="Search chats" title="Search chats" onClick={() => setPalette("root")}>
          <Search size={16} aria-hidden />
        </button>
      ) : null}
      {!code ? <>
      <button type="button" className="tbi" aria-label="Back" title={backTitle} aria-disabled={!trail.back} data-dim={!trail.back || undefined} onClick={() => trail.back && goBack()}>
        <ChevronLeft size={16} aria-hidden />
      </button>
      <button type="button" className="tbi" aria-label="Forward" title={forwardTitle} aria-disabled={!trail.forward} data-dim={!trail.forward || undefined} onClick={() => trail.forward && goForward()}>
        <ChevronRight size={16} aria-hidden />
      </button>
      </> : null}
      {code ? (
        <span className="code-project-title" title={projectName ?? "Orbyn Engineering"}>
          <Logo size={20} />
          <span>{projectName ?? "Orbyn Engineering"}</span>
        </span>
      ) : controls ? (
        <span className="titlebar-brand">
          <Logo size={20} />
          Orbyn Engineering
        </span>
      ) : null}
      <span ref={end} className="titlebar-end">
        {account && (small || phone) ? <SyncTitleButton view={account.view} reload={account.reload} /> : null}
        <EnvironmentIdentity />
        {!code && ledger && waiting > 0 ? (
          <span className="titlebar-waiting" role="status">
            <span className="status-dot" aria-hidden />
            {waiting} waiting on you
          </span>
        ) : null}
        {!settings ? <IdeModeSwitch /> : null}
        {controls ? <WindowMenu code={code} /> : null}
        {controls ? <WindowControls /> : null}
      </span>
    </header>
  );
}
