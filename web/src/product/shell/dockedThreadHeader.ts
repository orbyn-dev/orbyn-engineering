import { createContext, useContext } from "react";

export interface DockedThreadHeaderState {
  /** True when the thread is rendered inside the docked Code IDE pane. */
  active: boolean;
  /** True on phone/small narrow viewports where Code switches views via bottom tabs. */
  narrow: boolean;
  /** True when Code currently has an open active file. */
  hasActiveFile: boolean;
  /** Compact label (e.g. `Cargo.toml:1`) for the active Code file, if any. */
  fileLabel: string | null;
  /** Full relative path of the active Code file for tooltips. */
  filePath: string | null;
  /** Whether "Fix with Orbyn" can send the active file or selection to this thread. */
  canFix: boolean;
  /** Accessible tooltip explaining "Fix with Orbyn" availability. */
  fixTitle: string;
  /** Sends the active file or editor selection to this thread. */
  onFix(): void;
  /** Closes/hides the docked Thread pane (desktop only). */
  onClose(): void;
}

export const DockedThreadHeaderContext = createContext<DockedThreadHeaderState | null>(null);

export function useDockedThreadHeader(): DockedThreadHeaderState | null {
  return useContext(DockedThreadHeaderContext);
}
