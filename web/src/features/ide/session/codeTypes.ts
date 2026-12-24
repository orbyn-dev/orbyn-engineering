import type { FileContent } from "../../../api/types";

export type Tool = "Explorer" | "Search" | "Source Control";
export type Point = { line: number; column: number };
export type ConflictKind = "changed_on_disk" | "deleted_on_disk";
export type Document = {
  file: FileContent;
  text: string;
  pinned: boolean;
  saving?: boolean;
  conflict?: FileContent;
  conflictKind?: ConflictKind;
  recoveryBase?: string;
  jump?: Point & { restored?: boolean; claimFocus?(): boolean };
};
