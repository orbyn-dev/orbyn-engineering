import { Smartphone, Users } from "lucide-react";
import type { CrewPanelView } from "../../crew";
import { Pill } from "../../../ui/controls";
import type { MenuItem } from "../../../ui/Menu";

/** The Devices row after Review and comments: Beta when enabled, with the service's reason when it is disabled. */
export function deviceLauncherItem(enabled: boolean, reason: string): MenuItem {
  return {
    label: "Devices",
    icon: <Smartphone size={14} aria-hidden />,
    disabled: !enabled,
    title: enabled ? "Devices" : reason.slice(0, 160),
    content: (
      <span className="menu-device-row">
        <span className="menu-device-label">Devices <Pill tone="info">Beta</Pill></span>
        {enabled ? null : <span className="menu-device-reason">{reason.slice(0, 120)}</span>}
      </span>
    ),
    onSelect: () => {},
  };
}

/**
 * Crew views, drawn in the "+" launcher while Crew Preview is on, after the tabs. Its submenu lists the live views
 * (Background, Merge queue, Dashboard, Capacity, and Coverage) and choosing one opens or focuses the one Crew tab on that view.
 */
export function crewViewsItem(onOpen: (view: CrewPanelView) => void): MenuItem {
  return {
    label: "Crew views",
    icon: <Users size={14} aria-hidden />,
    children: [
      { label: "Background", onSelect: () => onOpen("background") },
      { label: "Merge queue", onSelect: () => onOpen("merge-queue") },
      { label: "Dashboard", onSelect: () => onOpen("dashboard") },
      { label: "Capacity", onSelect: () => onOpen("capacity") },
      { label: "Coverage", onSelect: () => onOpen("coverage") },
    ],
  };
}
