import {
  Bot, Cpu, FolderKanban, KeyRound, Keyboard,
  ShieldCheck, SlidersHorizontal, Wrench, type LucideIcon,
} from "lucide-react";
import type { SettingsSection } from "../../../product/state/route";

type Group = { label: string; icon: LucideIcon; sections: SettingsSection[] };

/** Top-level Settings sections in order. */
export const groups: Group[] = [
  { label: "Preferences", icon: SlidersHorizontal, sections: ["general", "keybindings"] },
  { label: "Workspace", icon: FolderKanban, sections: ["crew", "providers", "projects"] },
  { label: "Access & system", icon: ShieldCheck, sections: ["safety", "secrets", "maintenance"] },
];

/** Each page's icon in the side panel: one family, one stroke, no icon twice. */
export const sectionIcons: Record<SettingsSection, LucideIcon> = {
  general: SlidersHorizontal,
  crew: Bot,
  providers: Cpu,
  projects: FolderKanban,
  keybindings: Keyboard,
  safety: ShieldCheck,
  secrets: KeyRound,
  maintenance: Wrench,
};
