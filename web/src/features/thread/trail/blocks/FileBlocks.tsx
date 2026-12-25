import { Eye, FileDiff as FileDiffIcon, FileText, FolderOpen, SquarePen } from "lucide-react";
import { DROPPED_OUTPUT_LABEL, editDiff, isDroppedOutputNotice, readRange, sourceLines, pluralize, editStat } from "../../tools/toolCalls";
import { BlockHead } from "./BlockParts";
import { GenericBlock } from "./GenericBlock";
import { InspectItem } from "./InspectItem";
import { SourceLines } from "./SourceLines";
import type { BlockContext } from "./types";

/** A file read: its lines, with a way to open it in Code or quick peek. */
export function readBlock({ item, origin, path, shown, revealFile, peekFile, timing }: BlockContext) {
  const range = readRange(item);
  const dropped = isDroppedOutputNotice(item.result);
  const lines = dropped ? [] : sourceLines(item.result, range?.from ?? 1);
  return (
    <div className="cb">
      <BlockHead lead={<FileText size={14} />} note={range ? `lines ${range.from}${range.to !== null ? `–${range.to}` : ""}` : null}>
        {shown ?? "File"}
      </BlockHead>
      {dropped ? (
        <div className="co mute tool-empty" data-find-skip>
          {DROPPED_OUTPUT_LABEL}
        </div>
      ) : (
        <SourceLines lines={lines} total={lines.length} expandable id={item.key} />
      )}
      <div className="cf">
        {timing(dropped ? "Output not kept" : lines.length ? pluralize(lines.length, "line", "lines") : null)}
        {path ? (
          <>
            {peekFile ? (
              <button
                type="button"
                className="bt"
                aria-label={`Quick peek ${shown ?? path}`}
                title="Quick peek"
                onClick={() => peekFile(path, range?.from ?? null, range?.to ?? null)}
              >
                <Eye size={14} aria-hidden />
              </button>
            ) : null}
            <button
              type="button"
              className="bt"
              onClick={(event) => {
                if (event.altKey && peekFile) peekFile(path, range?.from ?? null, range?.to ?? null);
                else revealFile(path, range?.from ?? null, origin, undefined, range?.to ?? null);
              }}
            >
              <FolderOpen size={14} aria-hidden />
              <span>Open in Code</span>
            </button>
          </>
        ) : null}
        <InspectItem item={item} />
      </div>
    </div>
  );
}

/** A file edit as a small diff. */
export function editBlock({ item, running, origin, duration, path, shown, revealFile, peekFile, revealDiff, timing }: BlockContext) {
  const diff = editDiff(item);
  const stat = editStat(item);
  if (!diff) return <GenericBlock item={item} running={running} duration={duration} />;
  return (
    <div className="cb">
      <BlockHead lead={<SquarePen size={14} />}>{shown ?? "Files"}</BlockHead>
      <div className="hunk">
        {diff.removed.map((line, at) => (
          <div key={`d${at}`} className="del">
            <span data-find-skip />
            <span data-find-skip>−</span>
            <span>{line}</span>
          </div>
        ))}
        {diff.added.map((line, at) => (
          <div key={`a${at}`} className="add">
            <span data-find-skip />
            <span data-find-skip>+</span>
            <span>{line}</span>
          </div>
        ))}
      </div>
      <div className="cf">
        {timing(stat ? `+${stat.added} −${stat.removed}` : null)}
        {path ? (
          <>
            <button
              type="button"
              className="bt"
              onClick={(event) => {
                if (event.altKey && peekFile) peekFile(path, null, null);
                else revealFile(path, null, origin);
              }}
            >
              <FolderOpen size={14} aria-hidden />
              <span>Open in Code</span>
            </button>
            <button type="button" className="bt" onClick={() => revealDiff(path, origin)}>
              <FileDiffIcon size={14} aria-hidden />
              <span>Open in Diff</span>
            </button>
          </>
        ) : null}
        <InspectItem item={item} />
      </div>
    </div>
  );
}

/** A new file's content. */
export function createBlock({ item, running, origin, body, duration, path, shown, revealFile, peekFile, timing }: BlockContext) {
  const content = typeof body.content === "string" ? body.content : null;
  if (content === null) return <GenericBlock item={item} running={running} duration={duration} />;
  const lines = content.replace(/\n$/, "").split("\n").map((text, at) => ({ n: at + 1, text }));
  return (
    <div className="cb">
      <BlockHead lead={<FileText size={14} />}>{shown ?? "File"}</BlockHead>
      <SourceLines lines={lines} total={lines.length} expandable id={item.key} />
      <div className="cf">
        {timing(
          `${
            item.result === null || isDroppedOutputNotice(item.result) || /created successfully/i.test(item.result)
              ? "New file"
              : "File"
          } · ${pluralize(lines.length, "line", "lines")}`,
        )}
        {path ? (
          <>
            {peekFile ? (
              <button
                type="button"
                className="bt"
                aria-label={`Quick peek ${shown ?? path}`}
                title="Quick peek"
                onClick={() => peekFile(path, null, null)}
              >
                <Eye size={14} aria-hidden />
              </button>
            ) : null}
            <button
              type="button"
              className="bt"
              onClick={(event) => {
                if (event.altKey && peekFile) peekFile(path, null, null);
                else revealFile(path, null, origin);
              }}
            >
              <FolderOpen size={14} aria-hidden />
              <span>Open in Code</span>
            </button>
          </>
        ) : null}
        <InspectItem item={item} />
      </div>
    </div>
  );
}
