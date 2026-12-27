import { useMemo, useRef, useState } from "react";
import type { MessageHit } from "../../../../generated/MessageHit";
import type { MessageSearch } from "../../../../generated/MessageSearch";
import type { ThreadItem } from "../../../../product/timeline/types";
import { entryForMessage, type TimelineEntry } from "../../../../product/timeline/timeline";
import { navigate, useRoute } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../../../api/client";
import { useAsync } from "../../../../lib/useAsync";
import { radioKeys } from "../../../../ui/tabKeys";
import {
  allChatsHitContext,
  allChatsHitKey,
  allChatsNote,
  queryWords,
  snippetParts,
  type ExplainSearchScope,
} from "./allChatsSearch";
import { searchTranscript } from "./evidenceModel";

export interface ExplainSearchProps {
  items: readonly ThreadItem[];
  botName: string;
  entries: readonly TimelineEntry[];
}

/**
 * Explain → Search. Two scopes: "This worker" keeps the loaded-transcript search (unchanged);
 * "All chats" reads the service's whole-message search (same read as the command palette).
 * All-chats reads are keyed by scope/query so a late answer can never land on a newer query,
 * and opening a match reuses the command palette's reveal + thread navigation.
 */
export function ExplainSearch({ items, botName, entries }: ExplainSearchProps) {
  const [scope, setScope] = useState<ExplainSearchScope>("worker");
  const [query, setQuery] = useState("");
  const [submitted, setSubmitted] = useState("");
  const [nonce, setNonce] = useState(0);
  const threads = useWorkspace((state) => state.threads);
  const projects = useWorkspace((state) => state.projects.data);
  const route = useRoute();
  const currentProjectId = route.name === "thread" ? threads[route.id]?.project_id ?? null : null;

  // This worker: unchanged loaded-record search, computed only when that scope is showing.
  const results = useMemo(
    () => (scope === "worker" && submitted ? searchTranscript(items, submitted, botName) : []),
    [scope, items, submitted, botName],
  );
  const jumpTo = (messageId: string) => {
    const entryKey = entryForMessage(entries, messageId);
    if (!entryKey) return;
    const target = document.querySelector<HTMLElement>('[data-entry="' + CSS.escape(entryKey) + '"]');
    target?.scrollIntoView({ block: "center", behavior: "smooth" });
    target?.setAttribute("tabindex", "-1");
    target?.focus({ preventScroll: true });
  };

  // All chats: the shared service search. The keyed read aborts and ignores stale answers when the
  // scope or query changes; the loader carries the query it answered so old rows never draw under
  // a newer query. Nothing is fetched while the scope is This worker or nothing was submitted.
  const searchingAll = scope === "all" && submitted.length > 0;
  const tried = useRef("");
  const allChats = useAsync<{ query: string; search: MessageSearch | null }>(
    "explain:all-chats:" + scope + ":" + submitted + ":" + nonce,
    async (signal) => {
      tried.current = submitted;
      if (scope !== "all" || !submitted) return { query: submitted, search: null };
      return { query: submitted, search: await api.searchMessages(submitted, signal) };
    },
    { enabled: searchingAll },
  );
  const answer = scope === "all" && allChats.status === "ready" && allChats.data?.query === submitted
    ? allChats.data.search
    : null;
  const failure = scope === "all" && searchingAll && allChats.status === "error" && tried.current === submitted
    ? allChats.error
    : null;
  const failed = failure !== null && !allChats.refreshing;
  const loading = searchingAll && answer === null && !failed;

  const submit = () => {
    setSubmitted(query.trim());
    setNonce((value) => value + 1);
  };
  const openHit = (hit: MessageHit) => {
    // The command palette's own message navigation: mark the row to reveal, then open its thread.
    // This never sends a message or starts a run; drafts stay where they are.
    useUi.getState().revealMessage(hit.thread_id, hit.message_id);
    navigate({ name: "thread", id: hit.thread_id });
  };
  const fallbackWords = queryWords(submitted);
  const allWords = answer && answer.words.length > 0 ? answer.words : fallbackWords;

  return (
    <>
      <div
        className="crew-explain-scope"
        role="radiogroup"
        aria-label="Search scope"
        onKeyDown={(event) => radioKeys(event, (index) => setScope(index === 0 ? "worker" : "all"))}
      >
        <span className="crew-explain-scope-label">Scope</span>
        <button
          type="button"
          role="radio"
          aria-checked={scope === "worker"}
          tabIndex={scope === "worker" ? 0 : -1}
          className={"crew-explain-scope-option" + (scope === "worker" ? " active" : "")}
          onClick={() => setScope("worker")}
        >
          This worker
        </button>
        <button
          type="button"
          role="radio"
          aria-checked={scope === "all"}
          tabIndex={scope === "all" ? 0 : -1}
          className={"crew-explain-scope-option" + (scope === "all" ? " active" : "")}
          onClick={() => setScope("all")}
        >
          All chats
        </button>
      </div>
      <form className="crew-explain-search" role="search" onSubmit={(event) => { event.preventDefault(); submit(); }}>
        <input
          className="crew-explain-input"
          type="search"
          aria-label={scope === "worker" ? "Search " + botName + "'s loaded transcript" : "Search all chats"}
          placeholder={scope === "worker" ? "Search this worker's loaded transcript" : "Search all chats"}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <button type="submit" className="btn btn-secondary btn-small">Search</button>
      </form>

      {scope === "worker" ? (
        <>
          <p className="crew-explain-note" role="status" aria-live="polite">
            {submitted ? (results.length === 0 ? "No matches in the loaded transcript." : results.length + (results.length === 1 ? " result" : " results") + " in the loaded transcript.") : "Scope: this worker. Searches the loaded transcript only."}
          </p>
          {submitted ? (
            <ul className="crew-search-results" aria-label="Loaded transcript search results">
              {results.map((result) => (
                <li key={result.key} className="crew-search-row">
                  <div className="crew-search-body">
                    <b>{result.where}</b>
                    <small>{result.kind}</small>
                    <small>{result.snippet}</small>
                  </div>
                  {result.messageId && entryForMessage(entries, result.messageId) ? (
                    <button type="button" className="crew-explain-link" aria-label={`Jump to ${result.where}`} onClick={() => jumpTo(result.messageId ?? "")}>Jump</button>
                  ) : null}
                </li>
              ))}
            </ul>
          ) : null}
          <p className="crew-explain-note">
            This worker scope searches the loaded transcript only. Switch to All chats to search whole messages across chats with the service. Jumping never launches a run, keeps the draft and selection, and tool output, injected instructions and retries never become human questions.
          </p>
        </>
      ) : (
        <>
          {submitted === "" ? (
            <p className="crew-explain-note" role="status" aria-live="polite">
              Scope: all chats. Type a word and press Search to look across whole messages in every chat. Nothing is searched until you submit.
            </p>
          ) : null}
          {failed && failure ? (
            <div className="crew-search-error" role="alert">
              <span>Couldn't search chats · {failure.message} This worker search still works.</span>
              <button type="button" className="crew-explain-link" disabled={allChats.refreshing} onClick={() => allChats.reload()}>
                {allChats.refreshing ? "Retrying…" : "Retry"}
              </button>
            </div>
          ) : null}
          {loading ? (
            <p className="crew-explain-note" role="status" aria-live="polite">Searching chats…</p>
          ) : null}
          {answer ? (
            <p className="crew-explain-note" role="status" aria-live="polite">{allChatsNote(answer)}</p>
          ) : null}
          {answer && !answer.too_short && answer.hits.length > 0 ? (
            <ul className="crew-search-results" aria-label="All chats search results">
              {answer.hits.map((hit) => {
                const context = allChatsHitContext(hit, threads, projects, currentProjectId);
                const title = hit.thread_title.trim() || "Untitled chat";
                const parts = snippetParts(hit.snippet, allWords);
                return (
                  <li key={allChatsHitKey(hit)} className="crew-search-row">
                    <div className="crew-search-body">
                      <b>{title}</b>
                      <small>{context.label}</small>
                      <small className="crew-search-snippet">
                        {parts.length > 0
                          ? parts.map((part, index) => (
                            part.match
                              ? <mark key={index} className="crew-search-hit">{part.text}</mark>
                              : <span key={index}>{part.text}</span>
                          ))
                          : "No snippet was reported for this match."}
                      </small>
                    </div>
                    {context.available ? (
                      <button
                        type="button"
                        className="crew-explain-link"
                        aria-label={"Open thread: " + title}
                        onClick={() => openHit(hit)}
                      >
                        Open thread
                      </button>
                    ) : (
                      <small className="crew-search-unavailable">Unavailable</small>
                    )}
                  </li>
                );
              })}
            </ul>
          ) : null}
          <p className="crew-explain-note">
            All chats searches whole messages across chats with the service (up to 20 at a time) and highlights the words it matched. Opening a match goes to that chat at the message; nothing is sent or started and your draft stays where it is. A chat that is not in the loaded workspace is named as unavailable and never opened.
          </p>
        </>
      )}
    </>
  );
}
