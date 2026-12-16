import { Smartphone } from "lucide-react";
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
