import { FileText, Folder, FolderOpen, ChevronDown } from "lucide-react";
import type { ToolItem } from "../../../../product/timeline/types";
import { useOpenState } from "../../../../ui/openState";
import { DROPPED_OUTPUT_LABEL, ENTRIES_SHOWN, isDroppedOutputNotice, pluralize } from "../../tools/toolCalls";
import { BlockHead, Dot, FooterText, MoreBar } from "./BlockParts";
import { InspectItem } from "./InspectItem";

export function ListBlock({
  item,
  entries,
  duration,
  onOpen,
  onOpenEntry,
  shown,
}: {
  item: ToolItem;
  entries: string[];
  duration: string | null;
  onOpen: (() => void) | null;
  onOpenEntry?: ((entry: string, directory: boolean) => void) | null;
  shown: string | null;
}) {
  const [all, setAll] = useOpenState(`rows-all:${item.key}`, false);
  const dropped = isDroppedOutputNotice(item.result ?? item.output);
  return (
    <div className="cb">
      <BlockHead lead={<Folder size={14} />}>{shown ?? "Folder"}</BlockHead>
      {dropped ? (
        <div className="co mute tool-empty" data-find-skip>
          {DROPPED_OUTPUT_LABEL}
        </div>
      ) : entries.length ? (
        <div className={`rs ${all ? "" : entries.length > ENTRIES_SHOWN ? "cap6" : ""}`}>
          {entries.map((name, at) => {
            const isDir = name.endsWith("/");
            if (onOpenEntry) {
              return (
                <a
                  key={at}
                  href="#code"
                  className="r1 one"
                  style={{ textDecoration: "none", cursor: "pointer" }}
                  onClick={(event) => {
                    event.preventDefault();
                    onOpenEntry(name, isDir);
                  }}
                >
                  {isDir ? <Folder size={14} aria-hidden /> : <FileText size={14} aria-hidden />}
                  <span>{name}</span>
                </a>
              );
            }
            return (
              <div key={at} className="r1 one">
                {isDir ? <Folder size={14} aria-hidden /> : <FileText size={14} aria-hidden />}
                <span>{name}</span>
              </div>
            );
          })}
        </div>
      ) : (
        <div className="co mute tool-empty">Nothing here</div>
      )}
      {!dropped && entries.length > ENTRIES_SHOWN ? (
        <MoreBar
          icon={<ChevronDown size={14} aria-hidden className={all ? "up" : undefined} />}
          expanded={all}
          label={all ? "Show less" : `Show all ${entries.length} entries`}
          note=""
          onClick={() => setAll(!all)}
        />
      ) : null}
      <div className="cf">
        <FooterText>
          {dropped ? "Output not kept" : pluralize(entries.length, "entry", "entries")}
          {duration ? <> <Dot />{duration}</> : null}
        </FooterText>
        {onOpen ? (
          <button type="button" className="bt" onClick={onOpen}>
            <FolderOpen size={14} aria-hidden />
            <span>Open in Code</span>
          </button>
        ) : null}
        <InspectItem item={item} />
      </div>
    </div>
  );
}
