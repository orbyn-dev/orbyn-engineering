import { useEffect, useRef, useSyncExternalStore } from "react";
import type { KeybindingRule, KeybindingsView } from "../../api/types";
import { inDesktopApp } from "../../api/shell";
import { clientPlatform, isAltGraphInput, isMacClient, isMacPlatform } from "../../lib/platform";

export const actionCommand = (id: string) => `script.${id}.run`;
export const actionIdFromCommand = (command: string): string | null => /^script\.([A-Za-z0-9_-]{1,128})\.run$/.exec(command)?.[1] ?? null;

/** Handlers live with what they act on, and register while mounted. */
type CommandHandler = { run(argument?: string): boolean | void; available(argument?: string): boolean };
const handlers = new Map<string, Set<CommandHandler>>();

const hasHandler = (command: string, argument?: string) =>
  [...(handlers.get(command) ?? [])].some((handler) => handler.available(argument));

export function runHandlers(command: string, argument?: string): boolean {
  let handled = false;
  for (const handler of handlers.get(command) ?? []) {
    if (handler.available(argument) && handler.run(argument) !== false) handled = true;
  }
  return handled;
}

/**
 * A command sent to a screen that is not mounted yet: a route is a lazy chunk, so `navigate()` and a timer can finish before the
 * screen has registered its handler. Only the caller that asks for it queues (a key press on the wrong route must not run later,
 * when some other screen opens), one slot per command, and it is dropped after `PENDING_MS` if nothing takes it.
 */
const PENDING_MS = 5000;
const pending = new Map<string, { argument?: string; at: number }>();

/** Runs the handlers now; when none takes it, keeps it for the next handler of that command to register. */
export function runHandlersOrQueue(command: string, argument?: string): boolean {
  if (runHandlers(command, argument)) return true;
  pending.set(command, { argument, at: Date.now() });
  return false;
}

export function useCommand(command: string, handler: (argument?: string) => boolean | void, available: (argument?: string) => boolean = () => true) {
  const latest = useRef({ handler, available });
  useEffect(() => {
    latest.current = { handler, available };
  });
  useEffect(() => {
    const call: CommandHandler = { run: (argument) => latest.current.handler(argument), available: (argument) => latest.current.available(argument) };
    const set = handlers.get(command) ?? new Set();
    handlers.set(command, set);
    set.add(call);
    const waiting = pending.get(command);
    if (waiting) {
      pending.delete(command);
      if (Date.now() - waiting.at <= PENDING_MS && call.available(waiting.argument)) call.run(waiting.argument);
    }
    return () => {
      set.delete(call);
    };
  }, [command]);
}

const SHIFTED_CODE = /^(Digit|Bracket)/;

type ShortcutEvent = Pick<KeyboardEvent, "key" | "code" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey" | "getModifierState">;

const eventKey = (event: ShortcutEvent): string => {
  if (event.key === " ") return "space";
  if (event.key === "Escape") return "esc";
  // Shift changes the character, so the physical key names these.
  if (event.shiftKey && SHIFTED_CODE.test(event.code)) {
    if (event.code === "BracketLeft") return "[";
    if (event.code === "BracketRight") return "]";
    return event.code.slice(5);
  }
  return event.key.toLowerCase();
};

export function shortcutForEvent(event: ShortcutEvent): string | null {
  if (isAltGraphInput(event) || ["Meta", "Control", "Alt", "Shift", "AltGraph"].includes(event.key)) return null;
  const onMac = isMacClient();
  return [
    (onMac ? event.metaKey : event.ctrlKey) ? "mod" : null,
    onMac && event.ctrlKey ? "ctrl" : null,
    !onMac && event.metaKey ? "meta" : null,
    event.altKey ? "alt" : null, event.shiftKey ? "shift" : null,
    eventKey(event),
  ].filter(Boolean).join("+");
}

export function matchesKey(rule: string, event: KeyboardEvent): boolean {
  if (isAltGraphInput(event)) return false;
  const parts = rule.toLowerCase().split(/\+(?=.)/);
  const key = parts.pop();
  const has = (name: string) => parts.includes(name);
  const onMac = isMacClient();
  const wantsMeta = (has("mod") && onMac) || has("meta") || has("cmd");
  const wantsCtrl = (has("mod") && !onMac) || has("ctrl");
  return (
    event.metaKey === wantsMeta &&
    event.ctrlKey === wantsCtrl &&
    event.altKey === has("alt") &&
    event.shiftKey === has("shift") &&
    (key === "escape" ? "esc" : key) === eventKey(event)
  );
}

/**
 * `mod+w` is reserved. In the desktop app the page always takes it, so it never
 * closes the window; a browser closes the tab before the page hears it, so there a
 * `mod+w` rule also answers to the same key with `alt` in place of `mod`.
 */
export const isCloseKey = (rule: string) => {
  const parts = rule.toLowerCase().split(/\+(?=.)/);
  return parts.pop() === "w" && parts.includes("mod");
};

export function browserAlternate(rule: string): string | null {
  if (!isCloseKey(rule)) return null;
  const parts = rule.toLowerCase().split(/\+(?=.)/);
  const key = parts.pop();
  const rest = parts.filter((part) => part !== "mod" && part !== "alt");
  return ["alt", ...rest, key].join("+");
}

/** A rule's key, or its browser alternate outside the desktop app. */
export function ruleMatches(rule: string, event: KeyboardEvent, desktop: boolean): boolean {
  if (matchesKey(rule, event)) return true;
  const alternate = desktop ? null : browserAlternate(rule);
  return alternate !== null && matchesKey(alternate, event);
}

/** The reserved close key itself, as pressed. */
export const isReservedCloseEvent = (event: KeyboardEvent) => matchesKey("mod+w", event) || matchesKey("mod+shift+w", event);

export type WhenContext = Record<string, boolean>;

let terminalRules: KeybindingRule[] = [];
let terminalContext: () => WhenContext = () => ({ terminalFocus: true, editableFocus: true });

/** Reservation and dispatch must agree before a terminal yields a key to the app. */
export function actionShortcutAllowed(event: KeyboardEvent, context: WhenContext): boolean {
  return !event.repeat && !event.isComposing && !context.dialogOpen
    && Boolean(event.metaKey || event.ctrlKey || event.altKey || !context.editableFocus);
}

/** Keeps the rules that act inside a terminal, which reads the keyboard itself. */
export function setTerminalRules(rules: KeybindingRule[], context: () => WhenContext = () => ({ terminalFocus: true, editableFocus: true })) {
  terminalContext = context;
  terminalRules = rules.filter((rule) => !rule.remove && (/(^|[^!])terminalFocus/.test(rule.when ?? "")
    || actionIdFromCommand(rule.command) !== null));
}

/** True for a key the app owns while a terminal has focus, so xterm leaves it alone. */
export const isTerminalShortcut = (event: KeyboardEvent) => {
  const context = terminalContext();
  return terminalRules.some((rule) => ruleMatches(rule.key, event, inDesktopApp())
    && (actionIdFromCommand(rule.command) === null || (actionShortcutAllowed(event, context)
      && whenHolds(rule.when, context)
      && (hasHandler(rule.command) || hasHandler("projectActions.pending", rule.command)))));
};

/** `a && !b`, with `||` between alternatives. An unknown name is false. */
export function whenHolds(when: string | null, context: WhenContext): boolean {
  if (!when?.trim()) return true;
  return when.split("||").some((alternative) =>
    alternative.split("&&").every((term) => {
      const name = term.trim();
      return name.startsWith("!") ? !context[name.slice(1).trim()] : Boolean(context[name]);
    }),
  );
}

export const KEY_LABELS: Record<string, string> = {
  space: "Space",
  esc: "Esc",
  escape: "Esc",
  enter: "Enter",
  return: "Enter",
  tab: "Tab",
  backspace: "Backspace",
  delete: "Delete",
  insert: "Insert",
  home: "Home",
  end: "End",
  pageup: "PageUp",
  pagedown: "PageDown",
  up: "↑",
  down: "↓",
  left: "←",
  right: "→",
  arrowup: "↑",
  arrowdown: "↓",
  arrowleft: "←",
  arrowright: "→",
};

/** Shared modifier keycaps for macOS shortcut labels and compact badges. */
export const macModifier = { command: "⌘", control: "⌃", option: "⌥", shift: "⇧" } as const;

/** A rule's key as people write it: mod+o is ⌘O on macOS and Ctrl+O elsewhere. */
export function formatShortcut(rule: string, platform = clientPlatform()): string {
  const parts = rule.toLowerCase().split(/\+(?=.)/);
  const key = parts.pop() ?? "";
  const has = (name: string) => parts.includes(name);
  const onMac = isMacPlatform(platform);
  const modifiers: string[] = [];
  const add = (label: string) => {
    if (!modifiers.includes(label)) modifiers.push(label);
  };
  if (has("mod")) add(onMac ? macModifier.command : "Ctrl");
  if (has("ctrl")) add(onMac ? macModifier.control : "Ctrl");
  if (has("meta") || has("cmd")) add(onMac ? macModifier.command : "Meta");
  if (has("alt")) add(onMac ? macModifier.option : "Alt");
  if (has("shift")) add(onMac ? macModifier.shift : "Shift");
  const label = KEY_LABELS[key] ?? (key.length === 1 ? key.toUpperCase() : key.charAt(0).toUpperCase() + key.slice(1));
  return onMac ? `${modifiers.join("")}${label}` : [...modifiers, label].join("+");
}

/** Resolves the last active chord for `command` from an ordered rule list, honoring `remove: true` in order. */
export function resolveActiveCommandChord(rules: readonly KeybindingRule[], command: string): string | null {
  const active: string[] = [];
  for (const rule of rules) {
    if (rule.command !== command) continue;
    const key = rule.key.trim();
    if (!key) continue;
    if (rule.remove) {
      const norm = key.toLowerCase();
      for (let i = active.length - 1; i >= 0; i -= 1) if (active[i]!.toLowerCase() === norm) active.splice(i, 1);
    } else {
      active.push(key);
    }
  }
  return active.at(-1) ?? null;
}

/** The active key for a command, from the service's rules or the fallback. */
export function commandShortcut(rules: readonly KeybindingRule[] | null | undefined, command: string): string | null {
  const hasCommand = rules?.some((rule) => rule.command === command) ?? false;
  return resolveActiveCommandChord(hasCommand ? rules! : FALLBACK_RULES, command);
}

/**
 * What the Close tab items write for their key: the person's own rule for closing the open tab, else the built-in `mod+w`
 * (a rule list without the command, as before it loads). A removed rule leaves no key. A browser closes its own tab on
 * `mod+w`, so there the label is the alternate the rule also answers to.
 */
export function closeTabShortcut(rules: KeybindingRule[] | null | undefined, desktop = inDesktopApp()): string | undefined {
  const known = rules?.some((rule) => rule.command === "rightPanel.close") ?? false;
  const key = known ? commandShortcut(rules, "rightPanel.close") : "mod+w";
  if (!key) return undefined;
  return formatShortcut((desktop ? null : browserAlternate(key)) ?? key);
}

export const KEYMAP_RELOADED_EVENT = "orbyn:keymap-reloaded";

/** Notifies mounted settings views when the shell accepts an external keymap reload. */
export function notifyKeybindingsReloaded(view: KeybindingsView): void {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent<KeybindingsView>(KEYMAP_RELOADED_EVENT, { detail: view }));
  }
}

let activeRules: KeybindingRule[] | null = null;
const ruleListeners = new Set<() => void>();
export const getActiveKeybindingRules = (): KeybindingRule[] | null => activeRules;
export const setActiveKeybindingRules = (rules: KeybindingRule[] | null): void => { if (activeRules !== rules) { activeRules = rules; ruleListeners.forEach((fn) => fn()); } };
export const useShortcuts = (): KeybindingRule[] | null => useSyncExternalStore((fn) => (ruleListeners.add(fn), () => { ruleListeners.delete(fn); }), getActiveKeybindingRules, () => null);

/** What applies before the service's list arrives, or if it can't be read. */
export const FALLBACK_RULES: KeybindingRule[] = (
  [
    ["mod+b", "sidebar.toggle", null],
    ["mod+j", "terminal.toggle", null],
    ["mod+alt+b", "rightPanel.toggle", null],
    ["mod+t", "rightPanel.new", "rightPanelOpen && !terminalFocus"],
    // Maximise is the shift variant of the panel toggle, as appearance.cycle is of theme.select.
    ["mod+alt+shift+b", "rightPanel.maximize", "rightPanelOpen && !terminalFocus"],
    ["mod+shift+b", "threadPanel.toggle", "!terminalFocus"],
    ["mod+shift+d", "diff.toggle", "!terminalFocus && !dialogOpen"],
    ["mod+d", "composer.dictate", "!terminalFocus"],
    ["mod+n", "chat.new", "!terminalFocus"],
    ["mod+k", "commandPalette.toggle", "!terminalFocus"],
    ["mod+p", "filePicker.toggle", "!terminalFocus"],
    ["mod+o", "editor.openFavorite", null],
    ["mod+u", "usage.open", "!terminalFocus"],
    ["mod+f", "chat.find", "!terminalFocus && !previewFocus"],
    ["mod+shift+[", "thread.previous", null],
    ["mod+shift+]", "thread.next", null],
    ["mod+shift+c", "thread.copyReference", "!terminalFocus"],
    ["mod+shift+s", "thread.settle", "!terminalFocus"],
    ["mod+shift+p", "thread.pin", "!terminalFocus"],
    ["mod+alt+e", "ide.toggleMode", null],
    ["mod+alt+f", "focus.toggle", "!previewFocus"],
    ["mod+alt+p", "privacy.toggle", null],
  ] as const
).map(([key, command, when]) => ({ key, command, when, remove: false }));
