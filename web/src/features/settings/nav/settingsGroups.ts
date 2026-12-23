import {
  Archive, Bot, Brain, ChartColumn, CircleUserRound, Clock, Cpu, Folder, FolderTree, GitBranch,
  GitPullRequest, Info, Keyboard, List, MessageSquare, Palette, Puzzle, Shield, SlidersHorizontal, Sparkles, Wrench, type LucideIcon,
} from "lucide-react";
import type { SettingsSection } from "../../../product/state/route";

type Group = { label: string; icon: LucideIcon; sections: SettingsSection[] };

/** The three clusters in order, each with its pages in order. */
export const groups: Group[] = [
  { label: "Preferences", icon: SlidersHorizontal, sections: ["general", "appearance", "keybindings"] },
  { label: "Workspace & AI", icon: Folder, sections: ["chat", "threads", "providers", "projects", "source-control", "diffs", "worktrees", "crew"] },
  { label: "Privacy & System", icon: Shield, sections: ["secrets", "account", "maintenance", "about"] },
];

/** Pages outside Settings surfaced under "Open" in Settings search. */
export const destinations = [
  { name: "skills", label: "Skills", group: "Workspace & AI", keywords: "library commands", icon: Sparkles },
  { name: "memory", label: "Memory", group: "Workspace & AI", keywords: "notes saved context", icon: Brain },
  { name: "usage", label: "Usage", group: "Privacy & System", keywords: "limits quota costs", icon: ChartColumn },
  { name: "tasks", label: "Scheduled tasks", group: "Workspace & AI", keywords: "schedule work tasks jobs defaults", icon: Clock },
  { name: "archive", label: "Archive", group: "Workspace & AI", keywords: "history restore archived conversations", icon: Archive },
  { name: "plugins", label: "Plugins", group: "Workspace & AI", keywords: "voice computer use snap shot mcp connectors tools browser labs sem code mode beta", icon: Puzzle },
] as const;

/** Each page's icon in the side panel: one family, one stroke, no icon twice. */
export const sectionIcons: Record<SettingsSection, LucideIcon> = {
  general: SlidersHorizontal,
  appearance: Palette,
  keybindings: Keyboard,
  about: Info,
  chat: MessageSquare,
  threads: List,
  diffs: GitPullRequest,
  projects: Folder,
  "source-control": GitBranch,
  worktrees: FolderTree,
  crew: Bot,
  providers: Cpu,
  secrets: Shield,
  account: CircleUserRound,
  maintenance: Wrench,
};
