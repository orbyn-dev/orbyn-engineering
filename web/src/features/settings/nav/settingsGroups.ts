import {
  Archive, Bot, Brain, ChartColumn, CircleUserRound, Clock, Cpu, Folder, FolderTree, GitBranch,
  GitPullRequest, Info, KeyRound, Keyboard, List, MessageSquare, Palette, Plug, Puzzle, SlidersHorizontal, Sparkles, Wrench, type LucideIcon,
} from "lucide-react";
import type { SettingsSection } from "../../../product/state/route";

type Group = { label: string; icon: LucideIcon; sections: SettingsSection[] };

/** The six groups in order, each with its pages in order. The icon is the group's phone chip. */
export const groups: Group[] = [
  { label: "General", icon: SlidersHorizontal, sections: ["general", "appearance", "keybindings", "about"] },
  { label: "Chat & Code", icon: MessageSquare, sections: ["chat", "threads", "diffs"] },
  { label: "Projects", icon: Folder, sections: ["projects", "source-control", "worktrees"] },
  { label: "Crew & automation", icon: Bot, sections: ["crew"] },
  { label: "Connections & access", icon: Plug, sections: ["providers", "secrets"] },
  { label: "Account & usage", icon: CircleUserRound, sections: ["account", "maintenance"] },
];

/** Pages outside Settings surfaced under "Open" in Settings search. */
export const destinations = [
  { name: "skills", label: "Skills", group: "Projects", keywords: "library commands", icon: Sparkles },
  { name: "memory", label: "Memory", group: "Projects", keywords: "notes saved context", icon: Brain },
  { name: "usage", label: "Usage", group: "Account & usage", keywords: "limits quota costs", icon: ChartColumn },
  { name: "tasks", label: "Scheduled tasks", group: "Crew & automation", keywords: "schedule work tasks jobs defaults", icon: Clock },
  { name: "archive", label: "Archive", group: "Chat & Code", keywords: "history restore archived conversations", icon: Archive },
  { name: "plugins", label: "Plugins", group: "Connections & access", keywords: "voice computer use snap shot mcp connectors tools browser labs sem code mode beta", icon: Puzzle },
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
  secrets: KeyRound,
  account: CircleUserRound,
  maintenance: Wrench,
};
