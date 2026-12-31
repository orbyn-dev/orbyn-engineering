import { History, Sparkles, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { api } from "../../../../api/client";
import { isMacClient } from "../../../../lib/platform";
import { toFailure } from "../../../../lib/useAsync";
import { formatShortcutChord } from "../../../../product/shell/shortcutLabels";
import { routeHref } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { controlsOf } from "../terminalControls";
import { takeReportedCommands, useReportedCommands } from "../shellOutcomes";
import { completeAt, applyCompletion, completionPath } from "./completions";
import { HistoryPop, type HistoryScope } from "./HistoryPop";
import { historyAcross, recordCommand, recordExitCode, suggestion, useHistory } from "./history";
import { tokenize } from "./highlight";
import { ProposalCard, useProposal } from "./ProposalCard";
import { routeLine, type Mode } from "./route";
import { sendPrompt, takeBack, type Sent } from "./sendPrompt";
import { readEngineTarget, useEngineTarget, usePathListing, useShellDir } from "./useInputContext";

const HOLD_LINES = 4;
const HOLD_CHARS = 2000;
const UNDO_MS = 10_000;
/** A listing that is read quickly never flashes a row. */
const LOADING_AFTER_MS = 400;
const MODES: { mode: Mode; label: string }[] = [
  { mode: "suggest", label: "Suggest" },
  { mode: "shell", label: "Shell" },
  { mode: "engine", label: "Engine" },
];

/** The line an editor holds: typed text, or a long paste kept aside until it is reviewed and run. */
const isLong = (text: string) => text.split("\n").length > HOLD_LINES || text.length > HOLD_CHARS;

/**
 * The editor under a terminal: a real multi-line field with colour, history search and completions (W2), and a
 * local check that says where Enter will send the line, the shell or the thread's engine (W3). The decision is
 * always on screen, and an unclear line goes to the shell.
 */
export function TerminalInput({ threadId, keyOf }: { threadId: string; keyOf: string }) {
  const [mode, setModeState] = useState<Mode>("suggest");
  const [line, setLine] = useState("");
  const [cursor, setCursor] = useState(0);
  const [held, setHeld] = useState<string | null>(null);
  const [reviewing, setReviewing] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [keepInShell, setKeepInShell] = useState(false);
  const setMode = (next: Mode | ((current: Mode) => Mode)) => {
    setModeState(next);
    setKeepInShell(false);
    setConfirmed(false);
  };
  const [picked, setPicked] = useState(-1);
  const [dismissed, setDismissed] = useState(false);
  const [explicit, setExplicit] = useState(false);
  const [searching, setSearching] = useState<HistoryScope | null>(null);
  const [sent, setSent] = useState<{ text: string; to: Sent } | null>(null);
  const [askedRun, setAskedRun] = useState<string | null>(null);
  const [dismissedProposal, setDismissedProposal] = useState<string | null>(null);
  const [slow, setSlow] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const completionCaret = useRef<number | null>(null);
  // Apply the caret with the completed value, before another keystroke can move it.
  useLayoutEffect(() => {
    const at = completionCaret.current;
    if (at === null) return;
    completionCaret.current = null;
    field.current?.setSelectionRange(at, at);
  });
  const sending = useRef(false);
  const undoing = useRef(false);
  const retrying = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const ranProposal = useRef<string | null>(null);
  const thread = useWorkspace((state) => state.threads[threadId]);
  const projectThreads = useWorkspace((state) => state.threads);
  const pushToast = useUi((state) => state.pushToast);
  const engine = useEngineTarget(threadId);
  const offered = useProposal(threadId, askedRun);

  const history = useHistory(keyOf);
  /**
   * How the shell said the lines it finished ended, from its own marks. Each report is given once to the
   * oldest line of this terminal still unknown that carries the same command, so a row shows a result only
   * when the shell reported one. A shell that emits no marks reports nothing and the rows stay as they were.
   */
  const reported = useReportedCommands(keyOf);
  useEffect(() => {
    for (const command of takeReportedCommands(keyOf, reported)) {
      if (command.exitCode !== null) recordExitCode(keyOf, command.command, command.exitCode);
    }
  }, [reported, keyOf]);
  const full = held === null ? line : line === "" ? held : `${held}\n${line}`;
  // A response may only replace the draft it started with, including a held paste.
  const draftRevision = useRef(0);
  useLayoutEffect(() => {
    draftRevision.current += 1;
  }, [line, held]);
  const latestRef = useRef({ mode, full, keepInShell, held, reviewing, engine, thread });
  useLayoutEffect(() => {
    latestRef.current = { mode, full, keepInShell, held, reviewing, engine, thread };
  });
  const route = useMemo(() => routeLine(mode, full, engine, keepInShell), [mode, full, engine, keepInShell]);
  const tokens = useMemo(() => (route.target === "engine" ? [] : tokenize(line)), [route.target, line]);

  const word = useMemo(() => line.slice(0, cursor).split(/\s/).pop() ?? "", [line, cursor]);
  // Relative paths start from the folder the shell is in, when it has said (OSC 7) and it is inside the worktree.
  const { cwd, windows } = useShellDir(threadId, keyOf);
  const { dir: wantDir } = completionPath(word, cwd, windows);
  const { listDir, state: listing } = usePathListing(threadId, wantDir);
  const canComplete = held === null && searching === null && !dismissed && route.target === "shell";
  const completion = useMemo(
    () => (canComplete ? completeAt(line, cursor, { history: history.map((entry) => entry.command), listDir, cwd, windows }, explicit) : null),
    [canComplete, line, cursor, history, listDir, cwd, windows, explicit],
  );
  const ghost = mode !== "engine" && cursor === line.length && held === null ? suggestion(history, line) : "";
  const projectIds = useMemo(() => {
    const project = projectThreads[threadId]?.project_id;
    return Object.values(projectThreads).filter((entry) => entry.project_id === project).map((entry) => entry.id);
  }, [projectThreads, threadId]);
  // Only paths inside the worktree are listed, so only those can be waited for.
  const waitingOnPath = canComplete && completion === null && word.includes("/") && !word.startsWith("/") && !word.startsWith("~") && listing !== "idle";
  // Tab on a word nothing matches says so in one quiet row, once a folder listing is no longer being waited for.
  const noMatch = explicit && word !== "" && canComplete && completion === null && listing !== "loading" && !waitingOnPath;

  // The timer ends the Undo offer.
  useEffect(() => {
    if (!sent) return;
    const timer = setTimeout(() => setSent(null), UNDO_MS);
    return () => clearTimeout(timer);
  }, [sent]);

  useEffect(() => {
    if (!waitingOnPath || listing !== "loading") return void setSlow(false);
    const timer = setTimeout(() => setSlow(true), LOADING_AFTER_MS);
    return () => clearTimeout(timer);
  }, [waitingOnPath, listing]);

  const edit = (value: string, at = value.length) => {
    setLine(value);
    setCursor(at);
    setPicked(-1);
    setDismissed(false);
    setExplicit(false);
    setConfirmed(false);
    setKeepInShell(false);
  };
  const clear = () => {
    edit("");
    setHeld(null);
    setReviewing(false);
  };

  const runInShell = () => {
    const controls = controlsOf(keyOf);
    if (!controls) return;
    controls.write(`${full.replace(/\n/g, "\r")}\r`);
    recordCommand(keyOf, full);
    clear();
  };

  const sendToEngine = async () => {
    const liveThread = useWorkspace.getState().threads[threadId] ?? latestRef.current.thread;
    const liveFull = latestRef.current.full;
    if (sending.current || !liveThread) return;
    sending.current = true;
    const revision = draftRevision.current;
    const text = liveFull.trim();
    try {
      const to = await sendPrompt(liveThread, text);
      if (!mounted.current) return;
      setSent({ text: liveFull, to });
      setAskedRun(to.kind === "run" ? to.id : null);
      if (draftRevision.current === revision) clear();
      void useWorkspace.getState().refreshThread(threadId);
    } catch (failure) {
      // The text stays where it is, so nothing is lost and nothing ran.
      if (mounted.current) pushToast(`Couldn't send it. ${toFailure(failure).message}`);
    } finally {
      sending.current = false;
    }
  };

  const undo = async () => {
    if (!sent || undoing.current) return;
    undoing.current = true;
    const revision = draftRevision.current;
    const back = sent;
    const stopped = back.to.kind === "run";
    setSent(null);
    try {
      await takeBack(back.to);
      if (back.to.kind === "run") {
        const runId = back.to.id;
        setAskedRun((id) => id === runId ? null : id);
      }
      const restored = full === "" && draftRevision.current === revision;
      const result = stopped ? "Stopped the run that started." : "Took it out of the queue.";
      pushToast(restored ? `${result} Your text is back in the line.` : result);
      if (restored) {
        edit(back.text);
        field.current?.focus();
      }
      void useWorkspace.getState().refreshThread(threadId);
    } catch (failure) {
      // It was not taken back, so the offer stays and nothing is claimed.
      setSent((latest) => latest ?? back);
      pushToast(`${stopped ? "Couldn't stop the run" : "Couldn't take it out of the queue"}. ${toFailure(failure).message}`);
    } finally {
      undoing.current = false;
    }
  };

  const signIn = async () => {
    try {
      await navigator.clipboard.writeText(engine.signInCommand ?? "");
      pushToast(`Copied the ${engine.name} sign-in command. Run it in a terminal.`);
    } catch {
      pushToast("Couldn't copy the command.");
    }
  };

  /** Checks the engine once and sends the line only if it is now reachable and needs no second Enter. */
  const tryAgain = async () => {
    if (retrying.current) return;
    retrying.current = true;
    const revision = draftRevision.current;
    const startedFull = latestRef.current.full;
    try {
      await api.refreshEngines();
      if (!mounted.current) return;
      await useWorkspace.getState().refreshEngines();
      if (!mounted.current || revision !== draftRevision.current || latestRef.current.full !== startedFull) return;
      const latest = latestRef.current;
      const fresh = readEngineTarget(threadId);
      const next = routeLine(latest.mode, latest.full, fresh, latest.keepInShell);
      if (next.target === "blocked") {
        pushToast(`${fresh.name} still can't be reached.`);
      } else if (next.target === "engine") {
        if (latest.held !== null) {
          if (!latest.reviewing) setReviewing(true);
          return;
        }
        if (!next.confirm && latest.full.trim() !== "") await sendToEngine();
      }
    } catch (failure) {
      if (mounted.current) pushToast(`Couldn't check ${latestRef.current.engine.name}. ${toFailure(failure).message}`);
    } finally {
      retrying.current = false;
    }
  };

  const focusFieldIfInside = () => {
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || root.current?.contains(active)) {
      field.current?.focus();
    }
  };

  const runProposal = () => {
    if (!offered || offered.proposal.secret || ranProposal.current === offered.key) return;
    const controls = controlsOf(keyOf);
    if (!controls) return void pushToast("This terminal isn't open, so nothing was run.");
    ranProposal.current = offered.key;
    controls.write(`${offered.proposal.command}\r`);
    recordCommand(keyOf, offered.proposal.command);
    setDismissedProposal(offered.key);
    focusFieldIfInside();
  };
  const editProposal = () => {
    if (!offered || offered.proposal.secret) return;
    setDismissedProposal(offered.key);
    edit(offered.proposal.command);
    field.current?.focus();
  };

  const submit = () => {
    if (full.trim() === "" || route.target === "blocked") return;
    if (held !== null && !reviewing) return void setReviewing(true);
    if (route.target === "engine") {
      if (route.confirm && !confirmed) return void setConfirmed(true);
      void sendToEngine();
    } else runInShell();
  };

  const insert = (index: number) => {
    const item = completion?.items[index];
    if (!completion || !item) return;
    const next = applyCompletion(line, completion, item);
    completionCaret.current = next.cursor;
    edit(next.line, next.cursor);
  };

  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing) return;
    const meta = event.metaKey || event.ctrlKey;
    const isMac = isMacClient();
    const clearMod = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
    if (clearMod && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "k") {
      event.preventDefault();
      controlsOf(keyOf)?.clear();
    } else if (meta && event.key === "/") {
      event.preventDefault();
      setMode((current) => MODES[(MODES.findIndex((entry) => entry.mode === current) + 1) % MODES.length]?.mode ?? "suggest");
    } else if (event.ctrlKey && event.key.toLowerCase() === "r") {
      event.preventDefault();
      setSearching(event.shiftKey ? "project" : "shell");
    } else if (meta && event.key.toLowerCase() === "z" && sent && full === "") {
      event.preventDefault();
      void undo();
    } else if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (picked >= 0 && completion) insert(picked);
      else submit();
    } else if (event.key === "Tab" && !event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey && held === null && searching === null && route.target === "shell") {
      if (completion) {
        event.preventDefault();
        insert(Math.max(picked, 0));
      } else if (line.trim() !== "" && (!explicit || dismissed)) {
        event.preventDefault();
        setExplicit(true);
        setDismissed(false);
      } else if (explicit && !dismissed) {
        setDismissed(true);
      }
    } else if (event.key === "ArrowRight" && ghost && field.current?.selectionStart === line.length) {
      event.preventDefault();
      edit(line + ghost);
    } else if ((event.key === "ArrowDown" || event.key === "ArrowUp") && completion) {
      event.preventDefault();
      const count = completion.items.length;
      const down = event.key === "ArrowDown";
      setPicked(picked < 0 ? (down ? 0 : count - 1) : (picked + (down ? 1 : -1) + count) % count);
    } else if (event.key === "Escape") {
      if (completion || noMatch) setDismissed(true);
      else if (route.target === "engine" && mode === "suggest") setKeepInShell(true);
      else if (held !== null && reviewing) setReviewing(false);
    } else if (event.key === "Backspace" && line === "" && held !== null) {
      event.preventDefault();
      setHeld(null);
      setReviewing(false);
    }
  };

  const plainEnglishChip = mode === "suggest" && route.target === "engine" && !route.confirm && held === null;

  return (
    <div ref={root} className="term-input" data-target={route.target}>
      {sent ? (
        <div className="term-input-undo" role="status">
          <Sparkles size={14} aria-hidden />
          <span>
            {sent.to.kind === "run" ? `Sent to ${engine.name} as a prompt. Undo stops the run that started.` : "Queued behind the current run. Undo takes it out of the queue."}
          </span>
          <button type="button" className="text-action" onClick={() => void undo()}>
            Undo
          </button>
        </div>
      ) : null}
      <div className="term-input-head">
        <div role="group" aria-label="Where Enter sends the line" className="term-input-modes">
          {MODES.map((entry) => (
            <button key={entry.mode} type="button" aria-pressed={mode === entry.mode} onClick={() => setMode(entry.mode)}>
              {entry.label}
            </button>
          ))}
        </div>
        {plainEnglishChip ? (
          <button
            type="button"
            className="term-input-chip term-input-chip-action"
            data-target={route.target}
            aria-label={`Prompt to ${engine.name}`}
            onClick={submit}
          >
            {`Prompt to ${engine.name}`}
          </button>
        ) : route.target === "engine" || route.target === "blocked" ? (
          <span className="term-input-chip" data-target={route.target}>
            {route.target === "engine" ? `Prompt to ${engine.name}` : "Not sent"}
          </span>
        ) : null}
        <button type="button" className="text-action term-input-history" onClick={() => setSearching("shell")}>
          <History size={14} aria-hidden /> History
        </button>
      </div>
      {held !== null ? (
        <div className="term-input-held">
          <span>
            Pasted {held.split("\n").length} lines, {held.length} characters
          </span>
          <button type="button" aria-label="Remove the pasted text" className="text-action" onClick={() => { setHeld(null); setReviewing(false); focusFieldIfInside(); }}>
            <X size={14} aria-hidden />
          </button>
          <pre>{reviewing ? held : held.split("\n").slice(0, 2).join("\n")}</pre>
          {reviewing ? <p>Press Enter again to run all of it.</p> : null}
        </div>
      ) : null}
      <div className="term-input-edit" data-engine={route.target === "engine" ? "true" : undefined}>
        <span className="term-input-prompt" aria-hidden>
          {route.target === "engine" ? <Sparkles size={14} /> : "$"}
        </span>
        <div className="term-input-stack">
          <pre className="term-input-paint" aria-hidden>
            {tokens.map((token, at) => (
              <span key={at} data-kind={token.kind}>
                {token.text}
              </span>
            ))}
            <span className="term-input-ghost">{ghost}</span>
            {"\n"}
          </pre>
          <textarea
            ref={field}
            aria-label="Terminal input"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            rows={Math.min(6, Math.max(1, line.split("\n").length))}
            value={line}
            placeholder="Type a command, or ask a question"
            onChange={(event) => edit(event.target.value, event.target.selectionStart)}
            onSelect={(event) => setCursor(event.currentTarget.selectionStart)}
            onKeyDown={onKey}
            onPaste={(event) => {
              const text = event.clipboardData.getData("text");
              if (!isLong(text)) return;
              event.preventDefault();
              setHeld(held === null ? text : `${held}\n${text}`);
              setReviewing(false);
            }}
          />
        </div>
      </div>
      {searching !== null ? (
        <HistoryPop
          shell={history}
          project={historyAcross(projectIds)}
          scope={searching}
          onPick={(command) => { setSearching(null); edit(command); field.current?.focus(); }}
          onClose={() => { setSearching(null); field.current?.focus(); }}
        />
      ) : completion ? (
        <ul className="term-input-pop" role="listbox" aria-label="Completions">
          {completion.items.map((item, at) => (
            <li key={`${item.kind}:${item.insert}`} role="option" aria-selected={at === picked} onMouseDown={(event) => { event.preventDefault(); insert(at); }}>
              <code>{item.label}</code>
              <span>{item.detail}</span>
            </li>
          ))}
        </ul>
      ) : waitingOnPath && (slow || listing === "failed") ? (
        <div className="term-input-pop term-input-wait" role="status">
          <p>{listing === "failed" ? "Couldn't read this folder" : "Reading files…"}</p>
          <span>Enter runs the line as typed</span>
        </div>
      ) : noMatch ? (
        <div className="term-input-pop term-input-wait" role="status">
          <p>No suggestions for “{word}”.</p>
          <span>↵ still runs the line as typed.</span>
        </div>
      ) : null}
      {offered && offered.key !== dismissedProposal ? (
        <ProposalCard engine={engine.name} proposal={offered.proposal} busy={ranProposal.current === offered.key} onRun={runProposal} onEdit={editProposal} onCancel={() => { setDismissedProposal(offered.key); focusFieldIfInside(); }} />
      ) : null}
      <p className="term-input-note" role="status" aria-live="polite">
        {route.note}
        {plainEnglishChip ? (
          <button
            type="button"
            className="text-action"
            onClick={() => {
              setKeepInShell(true);
              field.current?.focus();
            }}
          >
            Keep in shell
          </button>
        ) : null}
        {route.target === "blocked" && route.why === "offline" ? (
          <button type="button" className="text-action" onClick={() => void tryAgain()}>
            Try again
          </button>
        ) : null}
        {route.target === "blocked" && route.why === "signed-out" ? (
          engine.signInCommand ? (
            <button type="button" className="text-action" onClick={() => void signIn()}>
              Sign in
            </button>
          ) : (
            <a className="text-action" href={routeHref({ name: "settings", section: "providers" })}>
              Sign in
            </a>
          )
        ) : null}
        {route.target === "blocked" && route.canRunInShell && route.why !== "secret" ? (
          <button type="button" className="text-action" onClick={() => { setMode("shell"); focusFieldIfInside(); }}>
            Run in the shell instead
          </button>
        ) : null}
        <span className="term-input-hints">
          {route.target === "engine" ? "↵ Send" : "↵ Run"} · {`${formatShortcutChord("mod+k")} Clear`}
        </span>
      </p>
    </div>
  );
}
