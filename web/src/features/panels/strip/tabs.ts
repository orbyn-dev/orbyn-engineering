import {
  Activity,
  Bot,
  Brain,
  CircleDot,
  FileDiff,
  File as FileIcon,
  GitBranch,
  Globe,
  Info,
  Library,
  MessageSquareText,
  MessagesSquare,
  Network,
  Plug,
  ShieldCheck,
  Smartphone,
  SquareTerminal,
  Workflow,
  type LucideIcon,
} from "lucide-react";
import { defaultOrder, fileName, issueTabLabel, parseBotTab, parseFileTab, type BuiltinTab, type RightTab } from "../../../product/state/ui";

/** Tabs whose body fills `.tabpanel` edge-to-edge with its own internal padding. */
export const FLUSH_TABS: ReadonlySet<RightTab> = new Set([
  "memory", "terminal", "side", "browser", "crew", "library", "diff",
]);

/** Primary Pass 582 tabs shown in the strip before secondary tabs. */
export const PRIMARY_TAB_IDS: readonly BuiltinTab[] = [
  "diff", "memory", "details", "terminal", "browser", "review",
];

/** The panel's surfaces, in the launcher's order. `label` is the tab's name and what it reads. A file tab is named by its file. */
export const RIGHT_TABS: { id: BuiltinTab; label: string; icon: LucideIcon }[] = [
  { id: "diff", label: "Changes", icon: FileDiff },
  { id: "memory", label: "Memory", icon: Brain },
  { id: "details", label: "Details", icon: Info },
  { id: "terminal", label: "Terminal", icon: SquareTerminal },
  { id: "browser", label: "Browser", icon: Globe },
  { id: "review", label: "Review", icon: MessageSquareText },
  { id: "activity", label: "Activity", icon: Activity },
  { id: "side", label: "Side chat", icon: MessagesSquare },
  // Drawn only while Crew Preview is on (docs/crew.md); the strip, the "+" and the row leave it out otherwise.
  { id: "crew", label: "Crew", icon: Workflow },
  { id: "tools", label: "Tools", icon: Plug },
  { id: "linked", label: "Linked threads", icon: Network },
  // Drawn only when the service reports devices (docs/devices.md); the strip and the "+" leave it out otherwise.
  { id: "devices", label: "Devices", icon: Smartphone },
  // Drawn only when the service reports a library (docs/execution-profiles-and-library.md, Part 2); the strip and the "+" leave it out otherwise.
  { id: "library", label: "Library", icon: Library },
  // Drawn only when the thread reports a review gate (`t-gate` / `x-gate-*`).
  { id: "gate", label: "Review gate", icon: ShieldCheck },
];

/** The launcher entries that already have a shortcut, by the command it runs. The rest show none. */
export const LAUNCHER_COMMANDS: Partial<Record<BuiltinTab, string>> = {
  diff: "diff.toggle",
  terminal: "terminal.toggle",
  browser: "preview.toggle",
};
/** The one line under "Waiting for the Orbyn service", by tab. The Browser is not here: it stays usable. */
export const WAITING_LINE: Partial<Record<BuiltinTab, string>> = {
  diff: "The diff comes back when the service does.",
  memory: "Memory shows again as soon as it is back.",
  details: "Thread details show again as soon as it is back.",
  terminal: "Terminals show again as soon as it is back.",
  activity: "Activity shows again as soon as it is back.",
  side: "Your side chats open again as soon as it is back. Nothing is lost.",
  crew: "Crew shows again as soon as it is back.",
  linked: "Linked threads show again as soon as it is back.",
  tools: "The tools list comes back when the service does.",
  devices: "Devices show again as soon as it is back.",
  library: "Your library shows again as soon as it is back.",
  review: "Your comments are kept here and show again when it is back.",
  gate: "The review gate comes back when the service does.",
};
/** Tabs that need this device's network. Diff, Files, Activity and the terminal keep working offline. */
export const NEEDS_NETWORK: readonly RightTab[] = ["browser", "side"];

/** `repoName` names the repository of a file tab that has one, so two files of the same name in two repositories are told apart; without a name the tab is its file's name alone. */
export function tabOf(id: RightTab, repoName?: (repoId: string) => string | undefined): { id: RightTab; label: string; icon: LucideIcon } {
  const botId = parseBotTab(id);
  if (botId !== null) return { id, label: botId, icon: Bot };
  const file = parseFileTab(id);
  if (file?.kind === "issue") return { id, label: issueTabLabel(file.key), icon: CircleDot };
  if (file?.kind === "worktree") return { id, label: "Worktree", icon: GitBranch };
  if (file) {
    const where = file.kind === "thread" && file.repoId !== undefined ? repoName?.(file.repoId) : undefined;
    return { id, label: where ? `${fileName(file.path)} (${where})` : fileName(file.path), icon: FileIcon };
  }
  return RIGHT_TABS.find((tab) => tab.id === id) ?? RIGHT_TABS[0]!;
}

/** Only ambiguous file tabs need a folder. Walk up one parent at a time until their labels differ. */
export function fileTabFolders(ids: readonly RightTab[], repoName?: (repoId: string) => string | undefined) {
  const groups = new Map<string, { id: RightTab; parents: string[] }[]>();
  for (const id of ids) {
    const file = parseFileTab(id);
    if (!file || !("path" in file)) continue;
    const { label } = tabOf(id, repoName);
    const group = groups.get(label) ?? [];
    group.push({ id, parents: file.path.split(/[\\/]/).filter(Boolean).slice(0, -1) });
    groups.set(label, group);
  }
  const folders = new Map<RightTab, string>();
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    for (const { id, parents } of group) {
      let depth = 1;
      while (depth < parents.length && group.some((other) =>
        other.id !== id && other.parents.slice(-depth).join("/") === parents.slice(-depth).join("/"),
      )) depth++;
      folders.set(id, parents.slice(-depth).join("/") || ".");
    }
  }
  return folders;
}

/** True when the row is not in its default order: "Reset tab order" shows only then. */
export const orderChanged = (order: readonly RightTab[]) => defaultOrder(order).some((id, at) => id !== order[at]);

/** Minimum width of a browser-style labelled tab (90 px) and its 2 px gap. */
export const TAB_MIN_PITCH = 92;
/** Width of the add button (26 px) and its 2 px gap. */
export const CTRL_PITCH = 28;
/** Default slot pitch used by tab strip drag/layout calculations. */
export const SLOT_PITCH = TAB_MIN_PITCH;

/**
 * How many tab slots the strip has. `room` is the strip's width less its padding and the end buttons;
 * each labelled tab takes at least 92 px (90 and a 2 px gap), and the add button takes 26 px and
 * the optional overflow button takes 44 px including its count. Each needs a gap before the next control.
 */
export function tabSlots(room: number, count: number, gap = 2): number {
  const tabPitch = TAB_MIN_PITCH - 2 + gap;
  const ctrlPitch = CTRL_PITCH - 2 + gap;
  const plain = Math.max(0, Math.floor((room - ctrlPitch) / tabPitch));
  if (count <= plain) return count;
  return Math.max(1, Math.floor((room - ctrlPitch - 44 - gap) / tabPitch));
}

/**
 * The tabs shown in the strip, in order, and the rest for the "..." menu. The first `slots` tabs show.
 * A tab chosen from the menu (`promoted`) keeps the last slot, and the open tab always shows: when it
 * is not among the first `slots` it takes the last slot too, and when it is the last of them nothing
 * takes the slot from it. `holder` is the tab now in the last slot against the order, or null.
 */
export function visibleTabs(ids: readonly RightTab[], active: RightTab | null, promoted: RightTab | null, slots: number): { shown: RightTab[]; hidden: RightTab[]; holder: RightTab | null } {
  if (slots >= ids.length) return { shown: [...ids], hidden: [], holder: null };
  const base = ids.slice(0, Math.max(1, slots));
  const last = base[base.length - 1];
  const hiddenActive = active && ids.includes(active) && !base.includes(active) ? active : null;
  const kept = promoted && ids.includes(promoted) && !base.includes(promoted) && active !== last ? promoted : null;
  const holder = hiddenActive ?? kept;
  const shown = holder ? [...base.slice(0, base.length - 1), holder] : base;
  return { shown, hidden: ids.filter((id) => !shown.includes(id)), holder };
}
