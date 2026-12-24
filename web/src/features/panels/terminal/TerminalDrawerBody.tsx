import { useCommand } from "../../../product/shell/shortcuts";
import { ChevronDown, Columns2, Eye, Maximize2, Minimize2, MessageSquare, Play, Plus, RotateCw, Rows2, SlidersHorizontal, Sparkles, Square, SquareTerminal, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type RefObject } from "react";
import { closeTerminal, listTerminals, listThreadScripts, startConsole, startTerminal } from "../api";
import type { TerminalInfo } from "../../../api/types";
import { elapsed } from "../../../lib/format";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useNow } from "../../../lib/useNow";
import { useDocumentVisible } from "./perf/visibility";
import { useUi } from "../../../product/state/ui";
import { Button, IconButton } from "../../../ui/controls";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { CommandBlocks } from "./blocks/CommandBlocks";
import { SilenceStrip } from "./attention/SilenceStrip";
import { useWaitingTerminals } from "./attention/store";
import { EndDialog } from "./EndDialog";
import { useClearAllBlocks } from "./useClearAllBlocks";
import { TerminalPanel } from "./TerminalPanel";
import { TerminalTabTrack } from "./TerminalTabTrack";
import { TerminalSearch } from "./TerminalSearch";
import { controlsOf, fitAllTerminals, terminalKey, watchTerminal } from "./terminalControls";
import { captureFocusReturn } from "../../../ui/focusReturn";
import { addTerminalChip } from "./terminalChip";
import { formatTerminalCwd } from "./terminalCwd";
import type { ProjectScript } from "../../../generated/ProjectScript";
import { runProjectAction } from "../../../product/composer/runProjectAction";
import { ProjectActionIcon } from "../../../product/ui/ProjectActionIcon";

export { TerminalBar, runningCount } from "./TerminalBar";
export { formatTerminalCwd } from "./terminalCwd";

const MAIN = "main";
/** Panes one tab holds; each is a shell of its own. */
export const MAX_PANES = 4;
type SplitDirection = "horizontal" | "vertical";

export function groupTerminals(terminals: readonly TerminalInfo[]): TerminalInfo[][] {
  const groups = new Map<string, TerminalInfo[]>();
  for (const terminal of terminals) groups.set(terminal.group, [...(groups.get(terminal.group) ?? []), terminal]);
  return [...groups.values()];
}

/** Terminal tabs, each a group of splits, and the project's scripts. */
export function TerminalDrawerBody({
  threadId,
  maximized = false,
  embedded = false,
  inPanelHost = false,
  paneHeight,
  selection,
  onToggleMaximize = () => undefined,
  onClose,
}: {
  threadId: string;
  maximized?: boolean;
  embedded?: boolean;
  /** True when mounted inside PanelHost, whose tab strip already owns the Terminal label and close action. */
  inPanelHost?: boolean;
  paneHeight?: number;
  /** The side panel keeps the group when the person checks another tool. */
  selection?: RefObject<{ threadId: string; group: string } | null>;
  onToggleMaximize?(): void;
  /** Hides the drawer; what runs keeps running. */
  onClose(): void;
}) {
  const terminals = useAsync(`terminals:${threadId}`, (signal) => listTerminals(threadId, signal));
  const scripts = useAsync(`scripts:${threadId}`, (signal) => listThreadScripts(threadId, signal));
  const [active, setActive] = useState(() => selection?.current?.threadId === threadId ? selection.current.group : MAIN);
  // A terminal opened here takes focus when it loads; one that was already there does not.
  const [focusId, setFocusId] = useState<string | null>(null);
  const [mainHidden, setMainHidden] = useState(false);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [watching, setWatching] = useState(false);
  const [commandBarOpen, setCommandBarOpen] = useState(false);
  const [searching, setSearching] = useState(false);
  const [searchFocus, setSearchFocus] = useState(0);
  const [statusSlot, setStatusSlot] = useState<HTMLSpanElement | null>(null);
  useEffect(() => {
    if (paneHeight === undefined) return;
    const id = requestAnimationFrame(() => fitAllTerminals());
    return () => cancelAnimationFrame(id);
  }, [paneHeight]);
  /** The panes a confirmation is about to end: one for a pane or a one-pane tab, every pane for a split tab. */
  const [ending, setEnding] = useState<TerminalInfo[] | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const pushToast = useUi((state) => state.pushToast);
  const { reload } = terminals;
  const reveal = useUi((state) => state.terminalReveal);
  const waiting = useWaitingTerminals(threadId);
  useEffect(() => {
    if (reveal?.threadId !== threadId) return;
    setActive(reveal.group); reload();
  }, [reveal, threadId, reload]);
  const groups = useMemo(() => groupTerminals(terminals.data ?? []), [terminals.data]);
  const tabs = groups.filter((group) => group[0]?.group !== MAIN);
  // With the main shell's tab closed, the first other tab is the one showing.
  const current = mainHidden && active === MAIN ? (tabs[0]?.[0]?.group ?? null) : active;
  useLayoutEffect(() => {
    if (selection) selection.current = current === null ? null : { threadId, group: current };
  }, [selection, threadId, current]);
  const empty = current === null;
  const shown = groups.find((group) => group[0]?.group === current);
  const fail = useCallback(
    (failure: unknown) => pushToast(`Couldn't do that. ${toFailure(failure).message}`),
    [pushToast],
  );
  const clearAll = useClearAllBlocks({ threadId, fail, pushToast });

  useEffect(() => {
    if (active !== MAIN && terminals.status === "ready" && !terminals.refreshing && !shown) {
      // After a close, the focus-return effect has moved to the surviving tab.
      // Show its output too, even if Main is outside the scrolled strip.
      setActive(root.current?.querySelector<HTMLElement>(".ptab:focus-within")?.dataset.group ?? MAIN);
    }
  }, [active, shown, terminals.status, terminals.refreshing]);

  const open = async (body: Record<string, string>) => {
    try {
      const made = await startTerminal(threadId, body);
      setActive(made.group);
      setFocusId(made.id);
      reload();
    } catch (failure) {
      fail(failure);
    }
  };
  /** One split at a time: a second press while the first shell is still opening does nothing. */
  const [splitting, setSplitting] = useState(false);
  const splitBusy = useRef(false);
  /** One new tab at a time: a second press while the first is still opening does nothing. */
  const newTabBusy = useRef(false);
  /** The waits for a just-opened tab's controls, stopped if the drawer goes before the line lands. */
  const newTabWaits = useRef(new Set<() => void>());
  /** Set when the drawer unmounts, so a tab that opens afterwards leaves no wait behind. */
  const unmounted = useRef(false);
  useEffect(() => {
    unmounted.current = false;
    const waits = newTabWaits.current;
    return () => {
      unmounted.current = true;
      for (const stop of waits) stop();
      waits.clear();
    };
  }, []);
  /** Writes the line once the new tab's own controls exist, holding it until that shell can take input. */
  const writeIntoNewTab = (key: string, text: string) => {
    const held: { stop?: () => void } = {};
    let wrote = false;
    const off = () => {
      held.stop?.();
      newTabWaits.current.delete(off);
    };
    held.stop = watchTerminal(key, (controls) => {
      if (wrote) return;
      wrote = true;
      if (controls.writeWhenReady) controls.writeWhenReady(text);
      else controls.write(text);
      off();
    });
    if (wrote) off();
    else newTabWaits.current.add(off);
  };
  /** Opens one more terminal the plus's way, selects and focuses it, then leaves the block's line ready in its input. */
  const openForRerun = async (text: string) => {
    if (newTabBusy.current) return;
    newTabBusy.current = true;
    try {
      const made = await startTerminal(threadId, {});
      if (unmounted.current) return;
      setActive(made.group);
      setFocusId(made.id);
      reload();
      writeIntoNewTab(terminalKey(threadId, made.id), text);
    } catch (failure) {
      fail(failure);
    } finally {
      newTabBusy.current = false;
    }
  };
  /** Why the shown tab cannot take a split in `direction`, or null when it can. A split group keeps the direction it has. */
  const splitBlock = (direction: SplitDirection): string | null => {
    const target = shown?.at(-1);
    if (!target) return "Terminal is not open yet";
    if (shown && shown.length >= MAX_PANES) return `A tab holds ${MAX_PANES} panes`;
    const has = shown?.[1]?.direction;
    if (has && has !== direction) return `This tab is split ${has === "vertical" ? "down" : "right"}`;
    return null;
  };
  /** Opens a new shell in the shown tab's group, beside or below the last pane, and puts focus in it. Only a press or a shortcut gets here. */
  const split = async (direction: SplitDirection) => {
    const target = shown?.at(-1);
    if (!target || splitBusy.current || splitBlock(direction) !== null) return false;
    splitBusy.current = true;
    setSplitting(true);
    try {
      const made = await startTerminal(threadId, { split_of: target.id, direction });
      setActive(made.group);
      setFocusId(made.id);
      reload();
    } catch (failure) {
      fail(failure);
    } finally {
      splitBusy.current = false;
      setSplitting(false);
    }
    return true;
  };
  /** The engine's own CLI resumed on this thread's session; the service says when it can't. */
  const openConsole = async () => {
    try {
      const made = await startConsole(threadId);
      setActive(made.group);
      setFocusId(made.id);
      reload();
    } catch (failure) {
      fail(failure);
    }
  };
  /** Ends these panes, each with one write; the list is read again whatever happened, and a failure is said once. */
  const close = async (panes: TerminalInfo[]) => {
    const results = await Promise.allSettled(panes.map((pane) => closeTerminal(threadId, pane.id)));
    const failed = results.find((result): result is PromiseRejectedResult => result.status === "rejected");
    if (failed) fail(failed.reason);
    reload();
  };
  /**
   * Where focus goes when a tab leaves: the neighbouring tab, else the "+". Remembered before the tab
   * goes (it leaves when the list is read again) and applied once the row has changed.
   */
  const focusBack = useRef<ReturnType<typeof captureFocusReturn> | null>(null);
  const rememberFocus = (group: string) => {
    if (embedded && !mainHidden && tabs.length === 1 && group !== MAIN) {
      focusBack.current = captureFocusReturn(root.current?.querySelector<HTMLElement>(".padd"));
      return;
    }
    const tabsNow = [...(root.current?.querySelectorAll<HTMLElement>(".term-head .ptab") ?? [])];
    const at = tabsNow.findIndex((tab) => tab.dataset.group === group);
    const neighbour = tabsNow[at + 1] ?? tabsNow[at - 1];
    focusBack.current = captureFocusReturn(neighbour?.querySelector<HTMLElement>("[role=tab]") ?? root.current?.querySelector<HTMLElement>(".padd"));
  };
  useLayoutEffect(() => {
    if (!focusBack.current) return;
    focusBack.current.restore();
    focusBack.current = null;
  }, [terminals.data, mainHidden]);
  /** Ends these panes; if any shell is still going the app asks once for all of them. The main shell's X only hides its tab here. */
  const endPanes = (panes: TerminalInfo[]) => {
    const first = panes[0];
    if (!first) return;
    if (panes.some((pane) => pane.alive)) setEnding(panes);
    else {
      rememberFocus(first.group);
      void close(panes);
    }
  };
  /** A pane's own X ends that pane only. */
  const end = (terminal: TerminalInfo) => endPanes([terminal]);
  /** A tab's X, End process and the close key end every pane of the tab, with one confirmation. */
  const endTab = (group: TerminalInfo[]) => endPanes(group.filter((pane) => pane.id !== MAIN));
  const hideMain = () => {
    rememberFocus(MAIN);
    setMainHidden(true);
    if (active === MAIN) setActive(tabs[0]?.[0]?.group ?? MAIN);
  };
  const run = async (script: ProjectScript) => {
    try {
      await runProjectAction(threadId, script);
    } catch (failure) {
      fail(failure);
    }
  };
  useCommand("terminal.new", () => void open({}));
  const canSplit = (direction: SplitDirection) => !splitting && splitBlock(direction) === null;
  const splitFromKey = (direction: SplitDirection) => {
    if (!canSplit(direction)) return false;
    void split(direction);
    return true;
  };
  useCommand("terminal.split", () => splitFromKey("horizontal"), () => canSplit("horizontal"));
  useCommand("terminal.splitVertical", () => splitFromKey("vertical"), () => canSplit("vertical"));
  useCommand("terminal.close", () => {
    const first = shown?.[0];
    if (shown && first && first.id !== MAIN) endTab(shown);
    else onClose();
  });
  const scriptList = scripts.data?.scripts ?? [];
  const [tabMenu, setTabMenu] = useState<{ x: number; y: number; group: TerminalInfo[] } | null>(null);
  const currentTerminal = shown?.[0] && shown[0].id !== MAIN ? shown[0] : null;
  const running = currentTerminal !== null && currentTerminal.alive && currentTerminal.script !== null;
  const visible = useDocumentVisible();
  const now = useNow(running && visible);
  const keyOf = (terminal: TerminalInfo) => terminalKey(threadId, terminal.id === MAIN ? undefined : terminal.id);
  const keysOf = (group: TerminalInfo[]) => (group.length > 0 ? group.map(keyOf) : [terminalKey(threadId, undefined)]);
  const outputOf = (terminal: TerminalInfo) => controlsOf(keyOf(terminal))?.output() ?? "";
  const registered = (group: TerminalInfo[]) => keysOf(group).some((key) => controlsOf(key) !== undefined);
  const copyAll = (group: TerminalInfo[]) => {
    const text = keysOf(group).map((key) => controlsOf(key)?.output() ?? "").filter(Boolean).join("\n");
    if (!text) {
      pushToast("Nothing to copy");
      return;
    }
    navigator.clipboard?.writeText(text).then(
      () => pushToast("Output copied"),
      () => pushToast("Couldn't copy the output"),
    );
  };
  const sendToAgent = (terminal: TerminalInfo) => {
    const output = outputOf(terminal);
    if (!output) return;
    const lines = output.split("\n").length;
    if (addTerminalChip(threadId, { title: "Terminal output", output, lineStart: 1, lineEnd: lines, command: terminal.title, exitCode: terminal.exit_code }, "Terminal output exceeds the message limit. Select a smaller excerpt.")) {
      pushToast("Output added to your message");
    }
  };
  const runAgain = (terminal: TerminalInfo) => {
    const script = scriptList.find((one) => one.name === terminal.script);
    if (script) void run(script);
  };
  const menuFor = (group: TerminalInfo[]): MenuItem[] => {
    const first = group[0];
    const there = registered(group);
    const here = group[0]?.group === shown?.[0]?.group;
    const canSplitHere = (direction: SplitDirection) => here && canSplit(direction);
    return [
      { label: "Split right", icon: <Columns2 size={14} aria-hidden />, disabled: !canSplitHere("horizontal"), onSelect: () => void split("horizontal") },
      { label: "Split down", icon: <Rows2 size={14} aria-hidden />, disabled: !canSplitHere("vertical"), onSelect: () => void split("vertical") },
      ...(mainHidden ? [{ label: "Show Terminal", onSelect: () => { setMainHidden(false); setActive(MAIN); } }] : []),
      { label: "Clear output", disabled: !there, separatorBefore: true, onSelect: () => keysOf(group).forEach((key) => controlsOf(key)?.clear()) },
      { label: "Copy all output", disabled: !there, onSelect: () => copyAll(group) },
      // The thread's own shell keeps blocks but the service does not list it as a terminal, so its tab's group is empty: clear `main`.
      ...clearAll.itemsFor(group.length === 0 ? [{ id: MAIN } as TerminalInfo] : group),
      { label: "Watch only", checkbox: true, selected: watching, onSelect: () => setWatching(!watching) },
      ...(embedded ? [
        { label: "Collapse terminal", icon: <ChevronDown size={14} aria-hidden />, onSelect: onClose },
      ] : []),
      ...(first && first.id !== MAIN && group.some((pane) => pane.alive)
        ? [{ label: "End process", icon: <Square size={14} aria-hidden />, destructive: true, separatorBefore: true, onSelect: () => endTab(group) }]
        : []),
    ];
  };
  const onTabMenu = (event: MouseEvent, group: TerminalInfo[]) => {
    event.preventDefault();
    setTabMenu({ x: event.clientX, y: event.clientY, group });
  };
  const onTabKey = (event: KeyboardEvent, group: TerminalInfo[]) => {
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
    event.preventDefault();
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    setTabMenu({ x: rect.left, y: rect.bottom, group });
  };
  const mainGroup = groups.find((group) => group[0]?.group === MAIN) ?? [];
  // The search key inside the drawer searches its output instead of reaching the shell: Cmd+F on a Mac
  // (Ctrl+F stays the shell's), Ctrl+F elsewhere. Pressed again while search is open, it returns to the field.
  const searchOpen = useRef(false);
  searchOpen.current = searching;
  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key.toLowerCase() !== "f" || event.altKey || event.shiftKey) return;
      const mac = /mac/i.test(navigator.platform || navigator.userAgent);
      const accel = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      if (!accel) return;
      if (!(event.target instanceof Node) || !root.current?.contains(event.target)) return;
      event.preventDefault();
      event.stopPropagation();
      if (searchOpen.current) setSearchFocus((count) => count + 1);
      else setSearching(true);
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, []);
  // Closing the search puts focus on the terminal itself.
  const wasSearching = useRef(false);
  useLayoutEffect(() => {
    if (searching) wasSearching.current = true;
    else if (wasSearching.current) {
      wasSearching.current = false;
      root.current?.querySelector<HTMLElement>(".terminal-splits .xterm-helper-textarea")?.focus();
    }
  }, [searching]);
  const searchKey = keyOf(shown?.[0] ?? { id: MAIN } as TerminalInfo);
  const hideSingleMainTab = embedded && !mainHidden && tabs.length === 0;
  return (
    <div className="terminal-drawer-body" ref={root}>
      <div
        className="terminal-tabs term-head"
        role={hideSingleMainTab ? "toolbar" : "tablist"}
        aria-label={hideSingleMainTab ? "Terminal actions" : "Terminals"}
        data-single={hideSingleMainTab ? "true" : undefined}
        data-panel-host={inPanelHost ? "true" : undefined}
      >
        <TerminalTabTrack
          groups={tabs}
          showMain={!mainHidden && !hideSingleMainTab}
          mainGroup={mainGroup}
          current={current}
          waiting={waiting}
          select={setActive}
          hideMain={hideMain}
          endTab={endTab}
          onTabMenu={onTabMenu}
          onTabKey={onTabKey}
        />
        {hideSingleMainTab && !inPanelHost ? <span className="term-head-label">Terminal</span> : null}
        <IconButton className="padd" label="New terminal" onClick={() => void open({})}><Plus size={14} aria-hidden /></IconButton>
        <span className="terminal-tabs-gap" />
        <span ref={setStatusSlot} className="term-head-status" />
        {embedded ? null : (
          <>
            <IconButton label="Clear terminal" onClick={() => keysOf(shown ?? mainGroup).forEach((key) => controlsOf(key)?.clear())}><Trash2 size={14} aria-hidden /></IconButton>
            <IconButton label="Watch only" pressed={watching} onClick={() => setWatching(!watching)}><Eye size={14} aria-hidden /></IconButton>
          </>
        )}
        <IconButton label="Open engine console" onClick={() => void openConsole()}><SquareTerminal size={14} aria-hidden /></IconButton>
        {scriptList.length > 0 ? (
          <IconButton
            label="Run a script"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              const menuHeight = 8 + scriptList.length * 30;
              const y = embedded || rect.top < menuHeight + 8 ? Math.max(8, rect.bottom + 4) : rect.top - menuHeight;
              setMenu({ x: Math.max(8, rect.left), y });
            }}
          >
            <Play size={14} aria-hidden />
          </IconButton>
        ) : null}
        {embedded ? (
          <>
            <IconButton label={commandBarOpen ? "Hide command bar" : "Toggle command bar"} pressed={commandBarOpen} onClick={() => setCommandBarOpen((open) => !open)}><Sparkles size={14} aria-hidden /></IconButton>
            <IconButton
              label="Terminal menu"
              aria-haspopup="menu"
              aria-expanded={tabMenu !== null}
              onClick={(event) => {
                const rect = event.currentTarget.getBoundingClientRect();
                setTabMenu({ x: Math.max(8, rect.right - 220), y: rect.bottom + 4, group: shown ?? mainGroup });
              }}
            >
              <SlidersHorizontal size={14} aria-hidden />
            </IconButton>
          </>
        ) : (
          <>
            <IconButton label="Split pane" disabled={!canSplit("horizontal")} onClick={() => void split("horizontal")}><Columns2 size={14} aria-hidden /></IconButton>
            <IconButton label={maximized ? "Restore" : "Maximise terminal"} onClick={onToggleMaximize}>{maximized ? <Minimize2 size={14} aria-hidden /> : <Maximize2 size={14} aria-hidden />}</IconButton>
          </>
        )}
        {inPanelHost ? null : <IconButton label="Collapse terminal" onClick={onClose}><ChevronDown size={14} aria-hidden /></IconButton>}
      </div>
      <SilenceStrip threadId={threadId} terminalIds={shown?.map((terminal) => terminal.id) ?? []} />
      {searching && !empty ? <TerminalSearch keyOf={searchKey} focusSignal={searchFocus} onClose={() => setSearching(false)} /> : null}
      {empty ? (
        <div className="term-empty">
          <span>No terminals open.</span>
          <Button small onClick={() => void open({})}>
            New terminal
          </Button>
          {mainHidden ? (
            <Button small tone="quiet" onClick={() => { setMainHidden(false); setActive(MAIN); }}>
              Show Terminal
            </Button>
          ) : null}
        </div>
      ) : (
        <div className="terminal-splits" data-direction={shown?.[1]?.direction ?? undefined}>
          {shown ? (
            shown.map((terminal) => (
              <div key={`${terminal.id}:${terminal.created_at}`} className="term-view">
                {shown.length > 1 ? (() => {
                  const title = terminal.id === MAIN ? "Terminal" : terminal.title;
                  const cwdLabel = formatTerminalCwd(terminal.cwd);
                  return (
                    <div className="term-view-title">
                      {terminal.alive && terminal.script ? <i className="spin" aria-label="Working" /> : null}
                      <span className="term-view-name" title={title}>{title}</span>
                      {cwdLabel ? (
                        <span className="term-view-cwd" title={terminal.cwd}>
                          {cwdLabel}
                        </span>
                      ) : null}
                      {terminal.id === MAIN ? null : (
                        <IconButton className="term-view-close" label={`Close pane ${terminal.title}`} onClick={() => end(terminal)}>
                          <X size={11} aria-hidden />
                        </IconButton>
                      )}
                    </div>
                  );
                })() : null}
                {/* Reads the service's blocks (docs/command-blocks.md); a shell that emits no marks leaves the terminal alone. A click writes a line into the shell, never a newline. */}
                <CommandBlocks
                  threadId={threadId}
                  terminalId={terminal.id}
                  cleared={clearAll.clears[terminal.id] ?? 0}
                  write={watching ? undefined : (text) => controlsOf(keyOf(terminal))?.write(text)}
                  onRunAgainInNewTab={watching ? undefined : (text) => void openForRerun(text)}
                  interrupt={watching ? undefined : () => controlsOf(keyOf(terminal))?.interrupt()}
                />
                <TerminalPanel
                  threadId={threadId}
                  observe={watching}
                  autoFocus={terminal.id === focusId}
                  embedded={embedded}
                  showInput={!embedded || commandBarOpen}
                  statusSlot={shown.length > 1 ? null : statusSlot}
                  {...(terminal.id === MAIN ? {} : { terminalId: terminal.id })}
                />
              </div>
            ))
          ) : current === MAIN ? (
            // The thread's own shell when the service does not list it as a tab: it still keeps blocks, so they are drawn here too.
            // The wrapper is there from the first render, so the shell is not remounted when the list arrives; the blocks wait for
            // the list, when the shown terminal is known.
            <div className="term-view">
              {terminals.status === "ready" ? (
                <CommandBlocks
                  threadId={threadId}
                  terminalId={MAIN}
                  cleared={clearAll.clears[MAIN] ?? 0}
                  write={watching ? undefined : (text) => controlsOf(terminalKey(threadId, undefined))?.write(text)}
                  onRunAgainInNewTab={watching ? undefined : (text) => void openForRerun(text)}
                  interrupt={watching ? undefined : () => controlsOf(terminalKey(threadId, undefined))?.interrupt()}
                />
              ) : null}
              <TerminalPanel threadId={threadId} observe={watching} embedded={embedded} showInput={!embedded || commandBarOpen} statusSlot={statusSlot} />
            </div>
          ) : (
            <TerminalPanel threadId={threadId} observe={watching} embedded={embedded} showInput={!embedded || commandBarOpen} statusSlot={statusSlot} />
          )}
        </div>
      )}
      {currentTerminal && running ? (
        <div className="term-dock" role="status">
          <i className="spin" aria-hidden />
          <span>Running · {elapsed(currentTerminal.created_at, now)}</span>
          <span className="term-dock-acts">
            <Button small disabled={controlsOf(keyOf(currentTerminal)) === undefined} onClick={() => controlsOf(keyOf(currentTerminal))?.clear()}>
              Clear
            </Button>
            {watching ? null : (
              <Button small onClick={() => controlsOf(keyOf(currentTerminal))?.interrupt()}>
                <Square size={12} aria-hidden />
                Stop
              </Button>
            )}
          </span>
        </div>
      ) : currentTerminal && !currentTerminal.alive && currentTerminal.exit_code !== null && currentTerminal.exit_code !== 0 ? (
        <div className="term-dock" data-tone="failed" role="status">
          <span className="term-failed">
            <X size={12} aria-hidden />
            Exited with code {currentTerminal.exit_code}
          </span>
          <span className="term-dock-title">{currentTerminal.title}</span>
          <span className="term-dock-acts">
            <Button small onClick={() => sendToAgent(currentTerminal)}>
              <MessageSquare size={12} aria-hidden />
              Send to the agent
            </Button>
            {currentTerminal.script && scriptList.some((one) => one.name === currentTerminal.script) ? (
              <Button small onClick={() => runAgain(currentTerminal)}>
                <RotateCw size={12} aria-hidden />
                Run again
              </Button>
            ) : null}
          </span>
        </div>
      ) : currentTerminal && !currentTerminal.alive ? (
        <div className="term-dock" role="status">
          <span>Ended</span>
          <span className="term-dock-acts">
            <Button small onClick={() => endTab(shown ?? [currentTerminal])}>
              Close tab
            </Button>
          </span>
        </div>
      ) : null}
      <Presence>{menu ? (
        <Menu
          {...menu}
          label="Scripts"
          onClose={() => setMenu(null)}
          items={scriptList.map((script) => ({ label: script.name, icon: <ProjectActionIcon icon={script.icon} />, onSelect: () => void run(script) }))}
        />
      ) : null}</Presence>
      <Presence>{tabMenu ? <Menu x={tabMenu.x} y={tabMenu.y} label="Terminal tab" items={menuFor(tabMenu.group)} onClose={() => setTabMenu(null)} /> : null}</Presence>
      {ending ? <EndDialog panes={ending} onConfirm={async () => {
          rememberFocus(ending[0]!.group);
          await close(ending);
        }} onClose={() => setEnding(null)} /> : null}
      {clearAll.dialog}
    </div>
  );
}
