import { Fragment, useId, useMemo, useState } from "react";
import { Dialog } from "../../../ui/Dialog";
import { FileTypeIcon } from "../../content";
import type { CodeSession } from "../session/codeSession";
import { useMatches } from "./CodeTools";
import { fuzzyMatch, parseQuickOpenQuery, useWorkspacePaths } from "./search/fuzzyMatch";

export type Command = { label: string; run(): void };

interface PickerRow {
  key: string;
  label: string;
  path?: string;
  indices: readonly number[];
  posLabel?: string;
  run(): void;
}

function renderFuzzyLabel(text: string, indices: readonly number[]) {
  if (indices.length === 0) return text;
  const set = new Set(indices);
  const parts: React.ReactNode[] = [];
  let i = 0;
  while (i < text.length) {
    const matched = set.has(i);
    let j = i + 1;
    while (j < text.length && set.has(j) === matched) j += 1;
    parts.push(
      matched
        ? <mark key={i} className="code-fuzzy-hl">{text.slice(i, j)}</mark>
        : <Fragment key={i}>{text.slice(i, j)}</Fragment>,
    );
    i = j;
  }
  return parts;
}

function splitPath(path: string): { name: string; dir: string; dirEnd: number } {
  const slash = path.lastIndexOf("/");
  if (slash <= 0) return { name: path, dir: "", dirEnd: 0 };
  return { dir: path.slice(0, slash), name: path.slice(slash + 1), dirEnd: slash };
}

function renderPickerLabel(label: string, path: string | undefined, indices: readonly number[]) {
  if (!path) {
    return <span className="code-picker-name">{renderFuzzyLabel(label, indices)}</span>;
  }
  const { name, dir, dirEnd } = splitPath(label);
  if (!dir) {
    return <span className="code-picker-name">{renderFuzzyLabel(name, indices)}</span>;
  }
  const nameStart = dirEnd + 1;
  const dirIndices = indices.filter((i) => i < dirEnd);
  const nameIndices = indices.filter((i) => i >= nameStart).map((i) => i - nameStart);
  return (
    <>
      <span className="code-picker-name">{renderFuzzyLabel(name, nameIndices)}</span>
      <span className="code-picker-dir">{renderFuzzyLabel(dir, dirIndices)}</span>
    </>
  );
}

export function FilePicker({
  session,
  commands,
  close,
  reveal,
  onSelectFile,
}: {
  session: CodeSession;
  commands?: Command[];
  close(): void;
  reveal(): void;
  onSelectFile?(path: string, jump?: { line: number; column: number }): void;
}) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const listId = useId();
  const parsed = useMemo(() => (commands ? { fileQuery: query } : parseQuickOpenQuery(query)), [commands, query]);
  const { hits, busy, error, truncated } = useMatches(session, commands ? "" : parsed.fileQuery, false);
  const workspacePaths = useWorkspacePaths(session, !commands);

  const openTarget = (path: string, jump?: { line: number; column: number }) => {
    if (onSelectFile) {
      onSelectFile(path, jump);
    } else {
      void session.open(path, true, jump);
    }
    reveal();
  };

  const rows: PickerRow[] = useMemo(() => {
    if (commands) {
      return commands
        .map((item) => {
          const hit = fuzzyMatch(query, item.label);
          return hit ? { item, hit } : null;
        })
        .filter((entry): entry is NonNullable<typeof entry> => entry !== null)
        .sort((a, b) => b.hit.score - a.hit.score)
        .map(({ item, hit }) => ({
          key: item.label,
          label: item.label,
          indices: hit.indices,
          run: item.run,
        }));
    }

    const state = session.store.getState();
    const jump = parsed.line !== undefined ? { line: parsed.line, column: parsed.column ?? 1 } : undefined;
    const posLabel = jump ? `:${jump.line}${jump.column > 1 ? `:${jump.column}` : ""}` : undefined;

    if (!parsed.fileQuery && jump && state.active) {
      const activePath = state.active;
      return [{
        key: `${activePath}${posLabel}`,
        label: activePath,
        path: activePath,
        indices: [],
        posLabel,
        run: () => openTarget(activePath, jump),
      }];
    }

    const orderedCandidates: string[] = [];
    const seen = new Set<string>();
    const add = (p: string) => {
      if (!p || seen.has(p)) return;
      seen.add(p);
      orderedCandidates.push(p);
    };

    if (parsed.fileQuery) {
      for (const hit of hits) add(hit.path);
    }
    for (const doc of state.docs) add(doc.file.path);
    for (let i = state.closedTabs.length - 1; i >= 0; i -= 1) add(state.closedTabs[i]!);
    for (const path of workspacePaths) add(path);

    if (!parsed.fileQuery) {
      return orderedCandidates.slice(0, 100).map((path) => ({
        key: path,
        label: path,
        path,
        indices: [],
        posLabel,
        run: () => openTarget(path, jump),
      }));
    }

    const matched: Array<{ path: string; score: number; indices: number[] }> = [];
    for (const path of orderedCandidates) {
      const m = fuzzyMatch(parsed.fileQuery, path);
      if (m) matched.push({ path, score: m.score, indices: m.indices });
    }
    matched.sort((a, b) => b.score - a.score);

    return matched.slice(0, 100).map(({ path, indices }) => ({
      key: path,
      label: path,
      path,
      indices,
      posLabel,
      run: () => openTarget(path, jump),
    }));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- openTarget only captures stable props.
  }, [commands, query, parsed, hits, workspacePaths, session]);

  const activeIndex = rows.length === 0 ? 0 : Math.min(index, rows.length - 1);
  const title = commands ? "Run command" : "Quick open";
  const select = (row: PickerRow) => {
    close();
    row.run();
  };

  return (
    <Dialog
      className="code-picker"
      title={title}
      onClose={close}
      showClose
      dismissOnBackdrop
      footer={
        <>
          <span><kbd>↑</kbd><kbd>↓</kbd> Navigate</span>
          <span><kbd>Enter</kbd> {commands ? "Run" : "Open"}</span>
          <span><kbd>Esc</kbd> Close</span>
        </>
      }
    >
      <div className="code-picker-search">
        <input
          className="code-input"
          data-dialog-focus
          aria-label={title}
          role="combobox"
          aria-autocomplete="list"
          aria-expanded="true"
          aria-controls={listId}
          aria-activedescendant={rows[activeIndex] ? "code-option-" + activeIndex : undefined}
          value={query}
          placeholder={commands ? "Search commands" : "Search files by name (or path:line:col)"}
          onChange={(e) => { setQuery(e.target.value); setIndex(0); }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || !rows.length) return;
            if (e.key === "Enter" && rows[activeIndex]) {
              e.preventDefault();
              select(rows[activeIndex]!);
            }
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              const next = (activeIndex + (e.key === "ArrowUp" ? -1 : 1) + rows.length) % rows.length;
              setIndex(next);
              document.getElementById("code-option-" + next)?.scrollIntoView?.({ block: "nearest" });
            }
          }}
        />
      </div>
      {error && <p className="code-picker-status" role="alert">{error}</p>}
      {truncated && !commands && <p className="code-picker-status" role="status">Partial results · Some files could not be searched.</p>}
      {!error && !truncated && query && rows.length === 0 && (
        <p className="code-picker-status" role="status">{busy ? "Searching…" : "No matches"}</p>
      )}
      <div id={listId} className="code-picker-list" role="listbox" aria-label={title}>
        {rows.map((row, i) => (
          <button
            type="button"
            role="option"
            id={"code-option-" + i}
            key={row.key}
            className="code-row code-picker-row"
            aria-label={row.label}
            aria-selected={activeIndex === i}
            data-current={activeIndex === i}
            onClick={() => select(row)}
          >
            {row.path && <FileTypeIcon path={row.path} size={13} className="code-tree-icon" />}
            <span className="code-picker-label">{renderPickerLabel(row.label, row.path, row.indices)}</span>
            {row.posLabel && <span className="code-picker-pos">{row.posLabel}</span>}
          </button>
        ))}
      </div>
    </Dialog>
  );
}
