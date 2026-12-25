import { Check, FolderOpen, ListChecks, RefreshCw, Smartphone } from "lucide-react";
import type { KeybindingRule } from "../../../api/types";
import { commandShortcut, formatShortcut } from "../../../product/shell/shortcuts";
import { SESSION_TAB, isDynamicTab, isSessionTab, useUi, type BuiltinTab, type RightTab } from "../../../product/state/ui";
import { Pill } from "../../../ui/controls";
import type { MenuItem } from "../../../ui/Menu";
import type { DevicesEntry } from "../../devices";
import type { PanelTabMeta } from "./PanelTabBar";
import { LAUNCHER_COMMANDS, PRIMARY_TAB_IDS, RIGHT_TABS, orderChanged } from "./tabs";

const SECONDARY_ORDER: readonly BuiltinTab[] = ["activity", "tools"];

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

/** Builds the unified `+` menu listing open tabs (with active/attention status), launchable tabs, Open file, and Reset tab order. */
export function buildPanelLauncherItems({
  rowIds,
  tab,
  order,
  waiting,
  phone,
  devices,
  rules,
  gitless,
  crewPreview,
  tabMeta,
  toggle,
  focusTab,
  reopenTab,
  resetTabs,
}: {
  rowIds: readonly RightTab[];
  tab: RightTab | null;
  order: readonly RightTab[];
  waiting: number;
  phone: boolean;
  devices: DevicesEntry;
  rules: KeybindingRule[] | undefined;
  gitless: boolean | undefined;
  crewPreview: boolean;
  tabMeta(id: RightTab): PanelTabMeta & { ariaLabel: string };
  toggle(id: RightTab): void;
  focusTab(id: RightTab): void;
  reopenTab(id: RightTab): void;
  resetTabs(): void;
}): MenuItem[] {
  const selectOpenOrReopen = (id: RightTab) => {
    if (rowIds.includes(id)) {
      if (tab !== id) toggle(id);
      focusTab(id);
    } else {
      reopenTab(id);
    }
  };
  const markOpen = (id: RightTab, item: MenuItem): MenuItem => {
    if (!rowIds.includes(id)) return item;
    const current = id === tab;
    const hasWaiting = id === "devices" && waiting > 0;
    return {
      ...item,
      label: hasWaiting ? `${item.label}, ${waiting} request${waiting === 1 ? "" : "s"} waiting` : item.label,
      selected: current,
      title: item.disabled ? item.title : current ? "Current tab" : "Open",
      content: (
        <span className="panel-menu-row">
          {item.content ?? <span>{item.label}</span>}
          {current ? (
            <Check size={14} aria-hidden />
          ) : hasWaiting ? (
            <span className="panel-menu-status" data-attention>Waiting</span>
          ) : (
            <span className="panel-menu-status">Open</span>
          )}
        </span>
      ),
    };
  };
  const devicesItem: MenuItem[] =
    phone || devices.state === "loading" || devices.state === "failed"
      ? []
      : [
          markOpen("devices", {
            ...deviceLauncherItem(devices.enabled, devices.reason),
            onSelect: () => selectOpenOrReopen("devices"),
          }),
        ];
  const launcherItem = (id: BuiltinTab): MenuItem | null => {
    const entry = RIGHT_TABS.find((one) => one.id === id);
    if (!entry) return null;
    const Icon = entry.icon;
    const key = LAUNCHER_COMMANDS[id] ? commandShortcut(rules, LAUNCHER_COMMANDS[id]!) : null;
    return markOpen(id, {
      label: entry.label,
      icon: <Icon size={14} aria-hidden />,
      shortcut: key ? formatShortcut(key) : undefined,
      disabled: gitless && id === "diff",
      onSelect: () => selectOpenOrReopen(id),
    });
  };
  const openFileItem: MenuItem = {
    label: "Open file…",
    icon: <FolderOpen size={14} aria-hidden />,
    shortcut: formatShortcut(commandShortcut(rules, "filePicker.toggle") ?? ""),
    onSelect: () => useUi.getState().setPalette("files"),
  };
  const builtIns = [
    ...PRIMARY_TAB_IDS.map(launcherItem),
    ...SECONDARY_ORDER.map(launcherItem),
    ...(crewPreview ? [launcherItem("crew")] : []),
    ...devicesItem,
  ].filter((item): item is MenuItem => item !== null);
  const dynamicItems: MenuItem[] = rowIds
    .filter((id) => isDynamicTab(id) && !isSessionTab(id))
    .map((id) => {
      const { label, title, ariaLabel, dirty, waiting: requests, icon: Icon, iconNode } = tabMeta(id);
      const current = id === tab;
      return {
        label: ariaLabel,
        title,
        selected: current,
        icon: iconNode ?? <Icon size={14} aria-hidden />,
        content: (
          <span className="panel-menu-row">
            <span>{label}</span>
            {current ? (
              <Check size={14} aria-hidden />
            ) : dirty || requests ? (
              <span className="panel-menu-status" data-attention>{dirty ? "Unsaved" : "Waiting"}</span>
            ) : (
              <span className="panel-menu-status">Open</span>
            )}
          </span>
        ),
        onSelect: () => {
          if (tab !== id) toggle(id);
          focusTab(id);
        },
      };
    });
  const extras: MenuItem[] = [
    ...dynamicItems,
    ...(crewPreview
      ? [
          markOpen(SESSION_TAB, {
            label: "Session",
            icon: <ListChecks size={14} aria-hidden />,
            onSelect: () => selectOpenOrReopen(SESSION_TAB),
          }),
        ]
      : []),
    openFileItem,
  ].map((item, at) => (at === 0 && builtIns.length > 0 ? { ...item, separatorBefore: true } : item));
  const reset: MenuItem = { label: "Reset tab order", icon: <RefreshCw size={14} aria-hidden />, separatorBefore: true, onSelect: resetTabs };
  return [...builtIns, ...extras, ...(orderChanged(order) ? [reset] : [])];
}
