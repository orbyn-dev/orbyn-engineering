import { useId, useState } from "react";
import { Dialog } from "../../../ui/Dialog";
import { useMatches } from "./CodeTools";
import type { CodeSession } from "../session/codeSession";

export type Command = { label: string; run(): void };

export function FilePicker({ session, commands, close, reveal }: {
  session: CodeSession; commands?: Command[]; close(): void; reveal(): void;
}) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const listId = useId();
  const { hits, busy, error, truncated } = useMatches(session, commands ? "" : query, false);
  const paths = query ? hits.map(hit => hit.path) : session.store.getState().docs.map(doc => doc.file.path);
  const rows = commands ? commands.filter(item => item.label.toLowerCase().includes(query.toLowerCase())) :
    paths.map(path => ({ label: path, run() { void session.open(path, true); reveal(); } }));
  const title = commands ? "Run command" : "Quick open";
  const select = (row: Command) => { close(); row.run(); };
  return <Dialog className="code-picker" title={title} onClose={close}>
    <input className="code-input" data-dialog-focus aria-label={title} role="combobox" aria-autocomplete="list" aria-expanded="true"
      aria-controls={listId} aria-activedescendant={rows[index] ? "code-option-" + index : undefined} value={query}
      placeholder={commands ? "Search commands" : "Search files by name"}
      onChange={e => { setQuery(e.target.value); setIndex(0); }}
      onKeyDown={e => {
        if (e.nativeEvent.isComposing || !rows.length) return;
        if (e.key === "Enter" && rows[index]) select(rows[index]);
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          const next = (index + (e.key === "ArrowUp" ? -1 : 1) + rows.length) % rows.length;
          setIndex(next);
          document.getElementById("code-option-" + next)?.scrollIntoView?.({ block: "nearest" });
        }
      }} />
    {error && <p role="alert">{error}</p>}
    {truncated && !commands && <p role="status">Partial results · Some files could not be searched.</p>}
    {!error && !truncated && query && rows.length === 0 && <p role="status">{busy ? "Searching…" : "No matches"}</p>}
    <div id={listId} role="listbox" aria-label={title}>
      {rows.map((row, i) => <button type="button" role="option" id={"code-option-" + i} key={row.label} className="code-row"
        aria-selected={index === i} data-current={index === i} onClick={() => select(row)}>{row.label}</button>)}
    </div>
  </Dialog>;
}
