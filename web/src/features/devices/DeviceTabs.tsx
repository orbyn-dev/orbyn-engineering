import { MoreHorizontal, Plus, X } from "lucide-react";
import { useEffect, useRef, useState, type FocusEvent, type KeyboardEvent } from "react";
import { Menu, type MenuItem } from "../../ui/Menu";
import { Presence } from "../../ui/Presence";
import { tabKeys } from "../../ui/tabKeys";
import type { Device } from "./contract";
import { plain, stateLabel, tabName } from "./model";

interface Editing { id: string; value: string; initial: string }

/**
 * The per-device tabs inside the Devices tab. A tab shows the person's label (the device name until renamed), closes
 * without shutting the device down, and its menu holds Float over chat, Rename, Setup and tools, Agent access and Shut
 * down. "+" lists the devices the service gave; there is no create. Renaming is inline: Return saves, Escape cancels,
 * and an empty name goes back to the device name.
 */
export function DeviceTabs({ devices, open, active, names, busy, initialMenu = false, onSelect, onClose, onRename, onFloat, onSetup, onAgentAccess, onShutdown }: {
  devices: Device[];
  open: string[];
  active: string | null;
  names: Record<string, string>;
  busy: boolean;
  /** The dev preview's device-float-docked-hint frame opens the tab menu without a click. */
  initialMenu?: boolean;
  onSelect(id: string): void;
  onClose(id: string): void;
  onRename(id: string, name: string): void;
  onFloat(id: string): void;
  onSetup(): void;
  onAgentAccess(): void;
  onShutdown(device: Device): void;
}) {
  const [picker, setPicker] = useState<{ x: number; y: number } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; id: string } | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const tabListRef = useRef<HTMLDivElement>(null);
  const tabRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const addButtonRef = useRef<HTMLButtonElement>(null);
  const pendingFocusTabId = useRef<string | null>(null);
  const pendingCloseFocus = useRef<{ closedId: string; nextTabId: string | null; wasActive: boolean } | null>(null);
  const cancelled = useRef(false);
  const menuOpened = useRef(false);

  const deviceOf = (id: string) => devices.find((device) => device.id === id);
  const labelOf = (device: Device) => tabName(names[device.id], plain(device.name, 60));
  const tabs = open.map(deviceOf).filter((device): device is Device => device !== undefined);
  const openKey = tabs.map((device) => device.id).join("\0");
  const activeTab = tabs.find((device) => device.id === active);
  const tabStopId = activeTab?.id ?? tabs[0]?.id ?? null;

  const editingId = editing?.id;
  useEffect(() => {
    if (editingId) {
      input.current?.focus();
      input.current?.select();
      return;
    }
    const targetId = pendingFocusTabId.current;
    if (!targetId) return;
    pendingFocusTabId.current = null;
    const activeEl = document.activeElement;
    if (activeEl === null || activeEl === document.body) {
      tabRefs.current.get(targetId)?.focus();
    }
  }, [editingId]);
  useEffect(() => {
    const pending = pendingCloseFocus.current;
    if (!pending) return;
    if (tabs.some((device) => device.id === pending.closedId)) return;
    pendingCloseFocus.current = null;
    const activeEl = document.activeElement;
    if (activeEl !== null && activeEl !== document.body) return;
    const preferredId = pending.wasActive ? (tabStopId ?? pending.nextTabId) : pending.nextTabId;
    const target = (preferredId ? tabRefs.current.get(preferredId) : null) ?? addButtonRef.current;
    target?.focus();
    // `openKey` tracks the exact ordered list of rendered tab ids.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openKey]);
  useEffect(() => {
    const list = tabListRef.current;
    if (!list) return;
    // Prefer whichever tab holds focus (e.g. after closing an inactive tab) and only adjust horizontal scrollLeft.
    const target =
      list.querySelector<HTMLElement>(".dev-tab-slot:focus-within") ??
      list.querySelector<HTMLElement>(".dev-tab-slot[data-on]");
    if (!target) return;
    const left = target.offsetLeft;
    const right = left + target.offsetWidth;
    if (left < list.scrollLeft) list.scrollLeft = left;
    else if (right > list.scrollLeft + list.clientWidth) list.scrollLeft = right - list.clientWidth;
  }, [active, openKey, editingId]);
  useEffect(() => {
    if (!initialMenu || menuOpened.current || !active) return;
    menuOpened.current = true;
    const rect = document.querySelector(".dev-tab-slot[data-on] .dev-tab-more")?.getBoundingClientRect();
    setMenu({ x: rect && rect.width > 0 ? rect.right - 200 : 220, y: rect && rect.height > 0 ? rect.bottom + 4 : 140, id: active });
  }, [initialMenu, active]);

  const pickable = devices.filter((device) => !open.includes(device.id));
  const chosen = menu ? deviceOf(menu.id) : undefined;

  const save = () => {
    if (!editing) return;
    if (editing.value.trim() !== editing.initial.trim()) onRename(editing.id, editing.value);
    setEditing(null);
  };
  const pickerItems: MenuItem[] = pickable.length === 0
    ? [{ label: "Every listed device is open", disabled: true, content: <span className="dev-menu-note">Every listed device is open</span> }]
    : pickable.map((device) => ({
        label: `${labelOf(device)}, ${stateLabel(device.state)}`,
        icon: <Plus size={14} aria-hidden />,
        onSelect: () => onSelect(device.id),
      }));
  const menuItems: MenuItem[] = chosen ? [
    { label: "Float over chat", onSelect: () => onFloat(chosen.id) },
    { label: "Rename", onSelect: () => { cancelled.current = false; const current = labelOf(chosen); setEditing({ id: chosen.id, value: current, initial: current }); } },
    { label: "Setup and tools…", separatorBefore: true, onSelect: onSetup },
    { label: "Agent access…", onSelect: onAgentAccess },
    ...(chosen.state === "booted" ? [{ label: "Shut down", destructive: true, onSelect: () => onShutdown(chosen) }] : []),
  ] : [];

  const revealFocused = (event: FocusEvent<HTMLElement>) => {
    const target = event.target;
    if (target instanceof HTMLElement && target !== event.currentTarget && typeof target.scrollIntoView === "function") {
      target.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  };

  const handleTabKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (editing || event.defaultPrevented || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
    tabKeys(event, (index) => {
      const target = tabs[index];
      if (target && target.id !== active) onSelect(target.id);
    });
  };

  return (
    <div className="dev-tabs">
      <div className="dev-tab-bar" onFocus={revealFocused}>
        <div ref={tabListRef} className="dev-tab-row" role="tablist" aria-label="Device tabs" onKeyDown={handleTabKeyDown}>
          {tabs.map((device, index) => {
            const name = labelOf(device);
            const on = device.id === active;
            return (
              <div className="dev-tab-slot" key={device.id} data-on={on || undefined}>
                {editing?.id === device.id ? (
                  <input
                    ref={input}
                    type="text"
                    size={1}
                    className="dev-tab-edit"
                    aria-label={`Rename ${name}`}
                    value={editing.value}
                    maxLength={60}
                    disabled={busy}
                    onChange={(event) => setEditing((prev) => (prev ? { ...prev, value: event.target.value } : null))}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        cancelled.current = true;
                        pendingFocusTabId.current = device.id;
                        save();
                      } else if (event.key === "Escape") {
                        event.preventDefault();
                        cancelled.current = true;
                        pendingFocusTabId.current = device.id;
                        setEditing(null);
                      }
                    }}
                    onBlur={() => { if (cancelled.current) { cancelled.current = false; return; } save(); }}
                  />
                ) : (
                  <button
                    ref={(node) => {
                      if (node) tabRefs.current.set(device.id, node);
                      else tabRefs.current.delete(device.id);
                    }}
                    type="button"
                    role="tab"
                    className="dev-tab"
                    aria-selected={on}
                    tabIndex={device.id === tabStopId ? 0 : -1}
                    title={name}
                    onClick={() => onSelect(device.id)}
                    onDoubleClick={() => { cancelled.current = false; setEditing({ id: device.id, value: name, initial: name }); }}
                  >
                    {name}
                  </button>
                )}
                {on ? (
                  <button
                    type="button"
                    className="dev-tab-more"
                    aria-label="Device tab menu"
                    aria-haspopup="menu"
                    aria-expanded={menu !== null}
                    onClick={(event) => {
                      const rect = event.currentTarget.getBoundingClientRect();
                      setMenu(menu ? null : { x: rect.right - 200, y: rect.bottom + 4, id: device.id });
                    }}
                  >
                    <MoreHorizontal size={14} aria-hidden />
                  </button>
                ) : null}
                <button
                  type="button"
                  className="dev-tab-close"
                  aria-label={`Close ${name} tab`}
                  disabled={busy}
                  onClick={() => {
                    const nextTab = tabs[index + 1] ?? tabs[index - 1] ?? null;
                    pendingCloseFocus.current = { closedId: device.id, nextTabId: nextTab?.id ?? null, wasActive: device.id === active };
                    onClose(device.id);
                  }}
                >
                  <X size={12} aria-hidden />
                </button>
              </div>
            );
          })}
        </div>
        <button
          ref={addButtonRef}
          type="button"
          className="dev-tab-add"
          aria-label="Open another device"
          aria-haspopup="menu"
          aria-expanded={picker !== null}
          onClick={(event) => {
            const rect = event.currentTarget.getBoundingClientRect();
            setPicker(picker ? null : { x: rect.right - 220, y: rect.bottom + 4 });
          }}
        >
          <Plus size={14} aria-hidden />
        </button>
      </div>
      {picker ? <Presence><Menu x={picker.x} y={picker.y} label="Open another device" items={pickerItems} onClose={() => setPicker(null)} /></Presence> : null}
      {menu ? <Presence><Menu x={menu.x} y={menu.y} label="Device tab menu" items={menuItems} onClose={() => setMenu(null)} /></Presence> : null}
    </div>
  );
}
