import {
  Camera,
  Code2,
  FlaskConical,
  Globe,
  Link2,
  Mic,
  MonitorSmartphone,
  Plug,
  Puzzle,
  SearchCode,
  Sparkles,
  type LucideIcon,
} from "lucide-react";

const ICON_BY_ID: Record<string, LucideIcon> = {
  streaming_voice: Mic,
  snap_shot: Camera,
  browser: Globe,
  sem: SearchCode,
  code_mode: Code2,
  devices: MonitorSmartphone,
  computer_use: Sparkles,
  labs: FlaskConical,
};

export function iconForPlugin(id: string, source?: string): LucideIcon {
  if (id in ICON_BY_ID) return ICON_BY_ID[id]!;
  if (source === "mcp" || id.startsWith("mcp:")) return Plug;
  if (source === "connector" || id.startsWith("connector:")) return Link2;
  return Puzzle;
}

export function PluginBadge({
  plugin,
}: {
  plugin: { beta?: boolean; status_badge?: string | null };
}) {
  const label = plugin.status_badge?.trim();
  if (!label) return null;
  return (
    <span className={plugin.beta ? "plugin-badge plugin-badge-beta" : "plugin-badge"}>
      {label}
    </span>
  );
}
