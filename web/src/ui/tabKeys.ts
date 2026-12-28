import type { KeyboardEvent } from "react";

/** Arrow keys, Home and End move between the tabs of a tab list and select the one reached. */
export function tabKeys(event: KeyboardEvent<HTMLElement>, select: (index: number) => void) {
  const tabs = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]')];
  const at = tabs.findIndex((tab) => tab === document.activeElement);
  if (at < 0) return;
  const next =
    event.key === "ArrowRight" ? (at + 1) % tabs.length
    : event.key === "ArrowLeft" ? (at - 1 + tabs.length) % tabs.length
    : event.key === "Home" ? 0
    : event.key === "End" ? tabs.length - 1
    : null;
  if (next === null) return;
  event.preventDefault();
  tabs[next]?.focus();
  select(next);
}

/** Arrow keys, Home and End move between the radios of a radiogroup and select the one reached. */
export function radioKeys(event: KeyboardEvent<HTMLElement>, select: (index: number) => void) {
  const all = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]'));
  const enabled = all.filter((radio) => !radio.matches(":disabled") && radio.getAttribute("aria-disabled") !== "true");
  const at = enabled.findIndex((radio) => radio === document.activeElement);
  if (at < 0) return;
  const next =
    event.key === "ArrowRight" || event.key === "ArrowDown" ? (at + 1) % enabled.length
    : event.key === "ArrowLeft" || event.key === "ArrowUp" ? (at - 1 + enabled.length) % enabled.length
    : event.key === "Home" ? 0
    : event.key === "End" ? enabled.length - 1
    : null;
  if (next === null) return;
  const target = enabled[next];
  if (!target) return;
  event.preventDefault();
  target.focus();
  select(all.indexOf(target));
}
