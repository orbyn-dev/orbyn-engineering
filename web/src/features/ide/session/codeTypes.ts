import type { FileContent } from "../../../api/types";

export type Tool = "Explorer" | "Search" | "Source Control";
export type Point = { line: number; column: number };
export type Document = {
  file: FileContent;
  text: string;
  pinned: boolean;
  saving?: boolean;
  conflict?: FileContent;
  recoveryBase?: string;
  jump?: Point & { restored?: boolean; claimFocus?(): boolean };
};
