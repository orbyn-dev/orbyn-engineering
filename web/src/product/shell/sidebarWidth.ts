import { useUi } from "../state/ui";

/** All desktop frames use the same default. Explicitly resized widths always win. */
export function useSidebarWidth(): number {
  return useUi((state) => state.sidebarWidth);
}
