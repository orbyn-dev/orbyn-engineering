import { create } from "zustand";

export type CrewPanelView = "background" | "merge-queue" | "dashboard" | "capacity" | "coverage";

interface CrewPanelFocus {
  /** Which view the "+" launcher asked the Crew side-panel tab to open on: read once, then cleared. */
  view: CrewPanelView | null;
  ask(view: CrewPanelView): void;
  clear(): void;
}

export const useCrewPanelFocus = create<CrewPanelFocus>((set) => ({
  view: null,
  ask: (view) => set({ view }),
  clear: () => set({ view: null }),
}));
