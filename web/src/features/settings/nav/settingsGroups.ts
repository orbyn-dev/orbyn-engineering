import {
  Archive, Bot, Brain, ChartColumn, Clock, Cpu, KeyRound, Puzzle,
  ShieldCheck, SlidersHorizontal, Sparkles, Wallet, Wrench, type LucideIcon,
} from "lucide-react";
import type { SettingsSection } from "../../../product/state/route";

type Group = { label: string; icon: LucideIcon; sections: SettingsSection[] };

/** The 7 calm top-level Settings sections in order (design frame: overhaul-settings-vault-bot). */
export const groups: Group[] = [
  {
    label: "Settings",
    icon: SlidersHorizontal,
    sections: ["general", "crew", "providers", "safety", "secrets", "budgets", "maintenance"],
  },
];

/** Pages outside Settings surfaced under "Open" in Settings search. */
export const destinations = [
  { name: "skills", label: "Skills", group: "Workspace", keywords: "library commands", icon: Sparkles },
  { name: "memory", label: "Memory", group: "Workspace", keywords: "notes saved context", icon: Brain },
  { name: "usage", label: "Usage", group: "Analytics", keywords: "limits quota costs", icon: ChartColumn },
  { name: "tasks", label: "Scheduled tasks", group: "Workspace", keywords: "schedule work tasks jobs defaults routines", icon: Clock },
  { name: "archive", label: "Archive", group: "Workspace", keywords: "history restore archived conversations", icon: Archive },
  { name: "plugins", label: "Plugins", group: "Workspace", keywords: "voice computer use snap shot mcp connectors tools browser labs sem code mode beta", icon: Puzzle },
] as const;

/** Each page's icon in the side panel: one family, one stroke, no icon twice. */
export const sectionIcons: Record<SettingsSection, LucideIcon> = {
  general: SlidersHorizontal,
  crew: Bot,
  providers: Cpu,
  safety: ShieldCheck,
  secrets: KeyRound,
  budgets: Wallet,
  maintenance: Wrench,
};
