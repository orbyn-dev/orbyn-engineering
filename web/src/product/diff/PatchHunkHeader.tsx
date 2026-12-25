import { useState, type MouseEvent, type ReactNode } from "react";
import { Copy, MoreHorizontal, SquarePen, Undo2 } from "lucide-react";
import type { HunkStaging } from "../../generated/HunkStaging";
import { IconButton } from "../../ui/controls";
import { Menu, type MenuItem } from "../../ui/Menu";
import { Presence } from "../../ui/Presence";
import { hunkLabel, type Row } from "./diffModel";
import { canRevert, heldReason, hunkPatch, type Hunk } from "./hunkModel";

function HunkMenuButton({ items, menuLabel, width, align = "start", children }: {
  items: MenuItem[];
  menuLabel: string;
  width?: number;
  align?: "start" | "end";
  children(props: { onClick(event: MouseEvent<HTMLElement>): void; "aria-expanded": boolean; "aria-haspopup": "menu" }): ReactNode;
}) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  return (
    <>
      {children({
        "aria-haspopup": "menu",
        "aria-expanded": at !== null,
        onClick: (event) => {
          const rect = event.currentTarget.getBoundingClientRect();
          setAt(at ? null : { x: align === "end" ? rect.right - (width ?? 160) : rect.left, y: rect.bottom + 4 });
        },
      })}
      <Presence>{at ? <Menu x={at.x} y={at.y} label={menuLabel} items={items} minWidth={width} onClose={() => setAt(null)} /> : null}</Presence>
    </>
  );
}

export const UNSTAGE_EDIT_TIP = "Unstage to edit";

/** What a hunk or a line of this file can do to the working tree or index; absent where the diff is only to read. */
export interface PatchActions {
  /** False for a file with no earlier version to go back to (a new file). */
  revertible: boolean;
  /** True in the Staged scope: lists staged-only hunks with Unstage hunk and Copy hunk, disabling line edits with "Unstage to edit". */
  stagedScope?: boolean;
  /** False for deleted/conflicted files whose lines cannot be edited on the new side. */
  linesEditable?: boolean;
  revert?(hunk: Hunk): Promise<void>;
  unstage?(hunk: Hunk): Promise<void>;
  unstageDisabledTip?: string;
  /** Writes line `number` (new side) from `was` to `next`; true when it was written. */
  saveLine?(number: number, was: string, next: string): Promise<boolean>;
}

export function PatchHunkHeader({
  row,
  hunk,
  hunkIndex,
  active,
  actions,
  staging,
  narrow,
  resolveEditTarget,
  onEdit,
  onConfirmRevert,
  onCopyToast,
  onPointerEnter,
}: {
  row: Row;
  hunk: Hunk | undefined;
  hunkIndex: number | undefined;
  active: boolean;
  actions?: PatchActions;
  staging?: readonly HunkStaging[];
  narrow?: boolean;
  resolveEditTarget(hunk: Hunk): Row | undefined;
  onEdit(row: Row): void;
  onConfirmRevert(hunk: Hunk): void;
  onCopyToast(): void;
  onPointerEnter(): void;
}) {
  const stagedView = actions?.stagedScope === true;
  const hasEdits = hunk !== undefined && hunk.rows.some((entry) => entry.line.kind === "add" || entry.line.kind === "del");
  const offered = hunk !== undefined && (stagedView ? hasEdits : canRevert(hunk) && actions?.revertible === true);
  const held = stagedView ? null : hunkIndex !== undefined ? heldReason(staging, hunkIndex) : null;
  const revertName = held ? `Revert hunk ${held.suffix}` : "Revert hunk";
  const editName = held ? `Edit a line ${held.suffix}` : "Edit a line";
  const copy = () => void navigator.clipboard?.writeText(hunkPatch(hunk!)).then(onCopyToast);
  const unstageDisabled = actions?.unstage === undefined;
  const unstageTip = actions?.unstageDisabledTip;
  const target = hunk ? resolveEditTarget(hunk) : undefined;

  return (
    <div className={`hh2 pd-hh${active ? " on" : ""}`} data-row={row.at} onPointerEnter={onPointerEnter}>
      <span>{hunkLabel(row.line.text)}</span>
      {offered ? (
        <span className="pd-ha">
          {stagedView ? (
            narrow ? (
              <HunkMenuButton
                menuLabel="Hunk actions"
                align="end"
                width={190}
                items={[
                  { label: "Unstage hunk", icon: <Undo2 size={14} aria-hidden />, disabled: unstageDisabled, title: unstageTip, onSelect: () => { if (actions.unstage) void actions.unstage(hunk); } },
                  ...(target ? [{ label: "Edit a line…", disabled: true, title: UNSTAGE_EDIT_TIP, icon: <SquarePen size={14} aria-hidden />, onSelect: () => undefined }] : []),
                  { label: "Copy hunk", icon: <Copy size={14} aria-hidden />, onSelect: copy },
                ]}
              >
                {(props) => (
                  <IconButton label="Hunk actions" {...props}>
                    <MoreHorizontal size={14} aria-hidden />
                  </IconButton>
                )}
              </HunkMenuButton>
            ) : (
              <>
                <button type="button" className="pd-hb" disabled={unstageDisabled} title={unstageTip} aria-description={unstageTip} onClick={() => { if (actions.unstage) void actions.unstage(hunk); }}>
                  <Undo2 size={12} aria-hidden />
                  Unstage hunk
                </button>
                {target ? (
                  <button type="button" className="pd-hb ic1" disabled aria-label="Edit a line" title={UNSTAGE_EDIT_TIP} aria-description={UNSTAGE_EDIT_TIP}>
                    <SquarePen size={12} aria-hidden />
                  </button>
                ) : null}
                <button type="button" className="pd-hb ic1" aria-label="Copy hunk" title="Copy hunk" onClick={copy}>
                  <Copy size={12} aria-hidden />
                </button>
              </>
            )
          ) : narrow ? (
            <HunkMenuButton
              menuLabel="Hunk actions"
              align="end"
              width={190}
              items={[
                { label: held ? revertName : "Revert hunk", icon: <Undo2 size={14} aria-hidden />, disabled: held !== null, title: held?.tip, onSelect: () => onConfirmRevert(hunk) },
                ...(target ? [{ label: held ? editName : "Edit a line…", disabled: held !== null, title: held?.tip, icon: <SquarePen size={14} aria-hidden />, onSelect: () => { const picked = resolveEditTarget(hunk); if (picked) onEdit(picked); } }] : []),
                { label: "Copy hunk", icon: <Copy size={14} aria-hidden />, onSelect: copy },
              ]}
            >
              {(props) => (
                <IconButton label="Hunk actions" {...props}>
                  <MoreHorizontal size={14} aria-hidden />
                </IconButton>
              )}
            </HunkMenuButton>
          ) : (
            <>
              <button type="button" className="pd-hb" disabled={held !== null} aria-label={held ? revertName : undefined} title={held?.tip} aria-description={held?.tip} onClick={() => onConfirmRevert(hunk)}>
                <Undo2 size={12} aria-hidden />
                Revert hunk
              </button>
              {target ? (
                <button type="button" className="pd-hb ic1" disabled={held !== null} aria-label={editName} title={held?.tip ?? "Edit a line"} aria-description={held?.tip} onClick={() => { const picked = resolveEditTarget(hunk); if (picked) onEdit(picked); }}>
                  <SquarePen size={12} aria-hidden />
                </button>
              ) : null}
              <button type="button" className="pd-hb ic1" aria-label="Copy hunk" title="Copy hunk" onClick={copy}>
                <Copy size={12} aria-hidden />
              </button>
            </>
          )}
        </span>
      ) : null}
    </div>
  );
}
