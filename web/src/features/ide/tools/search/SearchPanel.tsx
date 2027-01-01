import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { useStore } from "zustand";
import { ChevronRight, Filter, ReplaceAll } from "lucide-react";
import { canSendPersonKey } from "../../../../api/personKey";
import type { SearchHit } from "../../../../generated/SearchHit";
import { Button, IconButton } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import { FileTypeIcon } from "../../../content";
import { errorText, nameOf, parentDirOf, type CodeSession } from "../../session/codeSession";
import {
  buildReplaceAllSignature,
  buildSearchRegex,
  extractSearchAnchors,
  processAndGroupHits,
  replaceAllInFiles,
  replaceLineText,
  replaceSingleHit,
  searchOptionsEqual,
  type ProcessedHit,
  type ReplaceAllScope,
  type SearchOptions,
} from "./searchUtils";
import "./ideSearch.css";

interface SearchPanelProps {
  session: CodeSession;
  locked: boolean;
  reveal(): void;
  focusTick?: number;
}

function renderHighlightedSnippet(text: string, spans: readonly [number, number][]) {
  if (spans.length === 0) return text;
  const parts: React.ReactNode[] = [];
  let cursor = 0;
  spans.forEach(([start, end], idx) => {
    if (start > cursor) parts.push(<Fragment key={`t-${idx}`}>{text.slice(cursor, start)}</Fragment>);
    parts.push(<mark key={`m-${idx}`} className="code-search-hl">{text.slice(start, end)}</mark>);
    cursor = end;
  });
  if (cursor < text.length) parts.push(<Fragment key="tail">{text.slice(cursor)}</Fragment>);
  return parts;
}

export function SearchPanel({ session, locked, reveal, focusTick = 0 }: SearchPanelProps) {
  const query = useStore(session.store, (s) => s.query);
  const version = useStore(session.store, (s) => s.version);
  const findInputRef = useRef<HTMLInputElement>(null);

  const [replacement, setReplacement] = useState("");
  const [matchCase, setMatchCase] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [useRegex, setUseRegex] = useState(false);
  const [showFilters, setShowFilters] = useState(false);
  const [include, setInclude] = useState("");
  const [exclude, setExclude] = useState("");
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(() => new Set());
  const [preview, setPreview] = useState<ProcessedHit>();
  const [confirmScope, setConfirmScope] = useState<ReplaceAllScope | null>(null);
  const [busyAll, setBusyAll] = useState(false);
  const [summary, setSummary] = useState("");
  const [failure, setFailure] = useState("");
  const lockedRef = useRef(locked);
  lockedRef.current = locked;
  const mountedRef = useRef(true);
  const busyAllRef = useRef(false);
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);
  const isBlocked = () => lockedRef.current || !mountedRef.current;

  const [rawResult, setRawResult] = useState<{ hits: SearchHit[]; error?: string; busy?: boolean; truncated?: boolean }>({ hits: [] });

  useEffect(() => {
    if (focusTick <= 0) return;
    const input = findInputRef.current;
    if (input) {
      input.focus();
      input.select();
    }
  }, [focusTick]);

  const options: SearchOptions = useMemo(
    () => ({ matchCase, wholeWord, useRegex, include, exclude }),
    [matchCase, wholeWord, useRegex, include, exclude],
  );

  const anchors = useMemo(() => extractSearchAnchors(query, useRegex), [query, useRegex]);
  const anchorKey = anchors.join("\0");

  useEffect(() => {
    const activeAnchors = anchorKey ? anchorKey.split("\0") : [];
    if (!query || (useRegex && buildSearchRegex(query, { matchCase: false, wholeWord: false, useRegex: true }).error)) {
      setRawResult({ hits: [] });
      return;
    }
    if (useRegex && activeAnchors.length === 0) {
      // Regex without a literal anchor (e.g. `\d+`): search open buffers so results stay responsive.
      const openHits: SearchHit[] = [];
      for (const doc of session.store.getState().docs) {
        if (doc.file.binary) continue;
        doc.text.split(/\r?\n/).forEach((line, idx) => {
          openHits.push({ path: doc.file.path, line: idx + 1, text: line });
        });
      }
      setRawResult({ hits: openHits, truncated: true });
      return;
    }
    const ctrl = new AbortController();
    setRawResult({ hits: [], busy: true });
    const timer = setTimeout(() => {
      if (activeAnchors.length === 1) {
        void session.api.search(activeAnchors[0]!, true, ctrl.signal).then(
          (response) => { if (!ctrl.signal.aborted) setRawResult(response); },
          (err) => { if (!ctrl.signal.aborted) setRawResult({ hits: [], error: errorText(err) }); },
        );
        return;
      }
      void Promise.all(activeAnchors.map((anchor) => session.api.search(anchor, true, ctrl.signal))).then(
        (responses) => {
          if (ctrl.signal.aborted) return;
          const seen = new Set<string>();
          const merged: SearchHit[] = [];
          let truncated = false;
          for (const res of responses) {
            if (res.truncated) truncated = true;
            for (const hit of res.hits) {
              const key = `${hit.path}:${hit.line}`;
              if (seen.has(key)) continue;
              seen.add(key);
              merged.push(hit);
            }
          }
          setRawResult({ hits: merged, truncated });
        },
        (err) => { if (!ctrl.signal.aborted) setRawResult({ hits: [], error: errorText(err) }); },
      );
    }, 180);
    return () => {
      ctrl.abort();
      clearTimeout(timer);
    };
  }, [query, useRegex, anchorKey, session, version]);

  const { groups, totalLines, regex, regexError, skippedLongLines } = useMemo(
    () => processAndGroupHits(rawResult.hits, query, options),
    [rawResult.hits, query, options],
  );
  const isTruncated = Boolean(rawResult.truncated || skippedLongLines);
  const liveSignature = useMemo(
    () => buildReplaceAllSignature(query, replacement, options, groups, isTruncated),
    [query, replacement, options, groups, isTruncated],
  );

  useEffect(() => {
    if (!confirmScope || busyAll) return;
    if (
      query !== confirmScope.query
      || replacement !== confirmScope.replacement
      || !searchOptionsEqual(options, confirmScope.options)
    ) {
      setConfirmScope(null);
      setFailure("Search criteria changed. Review the updated matches and confirm Replace all again.");
      return;
    }
    if (rawResult.busy) return;
    if (rawResult.error) {
      setConfirmScope(null);
      setFailure("Search results could not be refreshed. Review matches and confirm Replace all again.");
      return;
    }
    if (liveSignature !== confirmScope.signature) {
      setConfirmScope(null);
      setFailure("Search results changed. Review the updated matches and confirm Replace all again.");
    }
  }, [confirmScope, busyAll, query, replacement, options, rawResult.busy, rawResult.error, liveSignature]);

  const toggleGroup = (path: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const openHit = (hit: ProcessedHit) => {
    let claimed = false;
    const targetJump = {
      line: hit.line,
      column: hit.column,
      claimFocus: () => {
        if (claimed) return false;
        claimed = true;
        return true;
      },
    };
    void session.open(hit.path, false, targetJump);
    reveal();
  };

  async function applySingle(hit: ProcessedHit) {
    if (!regex) return;
    setFailure("");
    const result = await replaceSingleHit(session, hit, regex, replacement, useRegex, isBlocked);
    if (!mountedRef.current) return;
    if (!result.ok) {
      setFailure(result.error ?? "Could not replace this line.");
      return;
    }
    setPreview(undefined);
    reveal();
  }

  async function applyAll() {
    if (!confirmScope || busyAllRef.current) return;
    if (isBlocked() || !canSendPersonKey()) {
      setFailure("This checkout is read-only.");
      return;
    }
    if (
      rawResult.busy
      || rawResult.error
      || query !== confirmScope.query
      || replacement !== confirmScope.replacement
      || !searchOptionsEqual(options, confirmScope.options)
      || liveSignature !== confirmScope.signature
    ) {
      setConfirmScope(null);
      setFailure("Search results changed. Review the updated matches and confirm Replace all again.");
      return;
    }
    busyAllRef.current = true;
    setBusyAll(true);
    setSummary("");
    setFailure("");
    try {
      const res = await replaceAllInFiles(
        session,
        confirmScope.groups,
        confirmScope.regex,
        confirmScope.replacement,
        confirmScope.options.useRegex,
        isBlocked,
      );
      if (!mountedRef.current) return;
      if (res.error) setFailure(res.error);
      const skippedNote = res.skippedFiles > 0 ? ` (${res.skippedFiles} skipped)` : "";
      setSummary(`Replaced ${res.replacedMatches} match${res.replacedMatches === 1 ? "" : "es"} in ${res.modifiedFiles} file${res.modifiedFiles === 1 ? "" : "s"}${skippedNote}`);
      setConfirmScope(null);
    } finally {
      busyAllRef.current = false;
      if (mountedRef.current) setBusyAll(false);
    }
  }

  const canReplaceAll = Boolean(!locked && canSendPersonKey() && regex && groups.length > 0 && !rawResult.busy && !busyAll);

  const openConfirmAll = () => {
    if (!canReplaceAll || !regex) return;
    setFailure("");
    setConfirmScope({
      query,
      replacement,
      options,
      regex,
      groups,
      signature: liveSignature,
    });
  };

  const statusText = regexError
    || rawResult.error
    || (rawResult.busy
      ? "Searching…"
      : isTruncated
        ? `${totalLines}+ matches (limit reached)`
        : `${totalLines} matching line${totalLines === 1 ? "" : "s"}${groups.length > 0 ? ` in ${groups.length} file${groups.length === 1 ? "" : "s"}` : ""}`);

  return (
    <>
      <div className="code-heading">
        <h3>Search</h3>
        <IconButton
          label="Toggle file filters"
          pressed={showFilters || Boolean(include || exclude)}
          onClick={() => setShowFilters((v) => !v)}
        >
          <Filter size={14} />
        </IconButton>
      </div>
      <div className="code-fields">
        <div className="code-search-row">
          <input
            ref={findInputRef}
            className="code-input"
            aria-label="Find in files"
            placeholder="Find in files"
            value={query}
            onChange={(e) => {
              session.store.setState({ query: e.target.value });
              setSummary("");
            }}
          />
          <div className="code-search-toggles" role="group" aria-label="Search options">
            <button
              type="button"
              className="code-search-toggle"
              aria-label="Match case"
              aria-pressed={matchCase}
              title="Match case"
              onClick={() => setMatchCase((v) => !v)}
            >
              Aa
            </button>
            <button
              type="button"
              className="code-search-toggle"
              aria-label="Match whole word"
              aria-pressed={wholeWord}
              title="Match whole word"
              onClick={() => setWholeWord((v) => !v)}
            >
              ab
            </button>
            <button
              type="button"
              className="code-search-toggle"
              aria-label="Use regular expression"
              aria-pressed={useRegex}
              title="Use regular expression"
              onClick={() => setUseRegex((v) => !v)}
            >
              .*
            </button>
          </div>
        </div>
        <div className="code-search-row">
          <input
            className="code-input"
            aria-label="Replace with"
            placeholder="Replace with"
            value={replacement}
            disabled={locked}
            onChange={(e) => setReplacement(e.target.value)}
          />
          <IconButton
            label="Replace all"
            disabled={!canReplaceAll}
            onClick={openConfirmAll}
          >
            <ReplaceAll size={14} />
          </IconButton>
        </div>
        {showFilters && (
          <div className="code-search-filters">
            <input
              className="code-input"
              aria-label="Files to include"
              placeholder="Include globs (e.g. src/**, *.ts)"
              value={include}
              onChange={(e) => setInclude(e.target.value)}
            />
            <input
              className="code-input"
              aria-label="Files to exclude"
              placeholder="Exclude globs (e.g. dist/**, *.test.ts)"
              value={exclude}
              onChange={(e) => setExclude(e.target.value)}
            />
          </div>
        )}
      </div>
      {query && <p role="status" className="code-search-status">{statusText}</p>}
      {summary && <p role="status" className="code-search-status">{summary}</p>}
      {!preview && !confirmScope && failure && <p role="alert">{failure}</p>}
      <div className="code-search-results">
        {groups.map((group) => {
          const isOpen = !collapsed.has(group.path);
          const dir = parentDirOf(group.path);
          return (
            <div className="code-search-group" key={group.path}>
              <button
                type="button"
                className="code-row code-search-file"
                aria-expanded={isOpen}
                title={group.path}
                onClick={() => toggleGroup(group.path)}
              >
                <ChevronRight size={13} className="code-tree-chev" data-open={isOpen ? "true" : undefined} aria-hidden="true" />
                <FileTypeIcon path={group.path} size={13} className="code-tree-icon" />
                <span className="code-search-file-name">{nameOf(group.path)}</span>
                {dir && <span className="code-search-file-dir">{dir}</span>}
                <span className="code-search-count">{group.hits.length}</span>
              </button>
              {isOpen && group.hits.map((hit) => (
                <div className="code-match code-search-hit" key={`${hit.path}:${hit.line}`}>
                  <button
                    type="button"
                    className="code-row"
                    title={`${hit.path}:${hit.line}:${hit.column}`}
                    onClick={() => openHit(hit)}
                  >
                    <span className="code-search-line">{hit.line}</span>
                    <span className="code-search-snippet">{renderHighlightedSnippet(hit.text, hit.spans)}</span>
                  </button>
                  {replacement.length > 0 && (
                    <Button
                      small
                      tone="quiet"
                      disabled={locked}
                      aria-label={`Preview replacement in ${hit.path} line ${hit.line}`}
                      onClick={() => { setPreview(hit); setFailure(""); }}
                    >
                      Preview
                    </Button>
                  )}
                </div>
              ))}
            </div>
          );
        })}
      </div>
      {preview && regex && (
        <Dialog
          title={`Replace in ${preview.path} · ${preview.line}`}
          onClose={() => setPreview(undefined)}
          footer={(
            <>
              <Button onClick={() => setPreview(undefined)}>Cancel</Button>
              <Button tone="primary" onClick={() => void applySingle(preview)}>Apply to editor</Button>
            </>
          )}
        >
          <pre className="code-minus">{preview.text}</pre>
          <pre className="code-plus">{replaceLineText(preview.text, regex, replacement, useRegex)}</pre>
          {failure && <p role="alert">{failure}</p>}
        </Dialog>
      )}
      {confirmScope && (
        <Dialog
          title="Replace all matches?"
          busy={busyAll}
          fallbackFocus={() => findInputRef.current}
          onClose={() => { if (!busyAll) setConfirmScope(null); }}
          footer={(
            <>
              <Button disabled={busyAll} onClick={() => setConfirmScope(null)}>Cancel</Button>
              <Button
                tone="primary"
                busy={busyAll}
                disabled={busyAll || locked || !canSendPersonKey() || Boolean(rawResult.busy) || Boolean(rawResult.error) || liveSignature !== confirmScope.signature}
                onClick={() => void applyAll()}
              >
                Replace all
              </Button>
            </>
          )}
        >
          <p>
            Replace matches for <code>{confirmScope.query}</code> across {confirmScope.groups.length} file{confirmScope.groups.length === 1 ? "" : "s"}?
            Unsaved tabs are updated in place; unopened files are saved to disk.
          </p>
          <p className="code-search-confirm-files">
            {confirmScope.groups.slice(0, 5).map((group) => group.path).join(", ")}
            {confirmScope.groups.length > 5 ? ` (+${confirmScope.groups.length - 5} more)` : ""}
          </p>
          {rawResult.busy && !busyAll && <p role="status">Refreshing search results…</p>}
          {(locked || !canSendPersonKey()) && !failure && <p role="alert">This checkout is read-only.</p>}
          {failure && <p role="alert">{failure}</p>}
        </Dialog>
      )}
    </>
  );
}
