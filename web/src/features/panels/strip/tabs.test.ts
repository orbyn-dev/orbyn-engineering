// @vitest-environment node
import { expect, it } from "vitest";
import { RIGHT_TAB_IDS, type RightTab } from "../../../product/state/ui";
import { CTRL_PITCH, FLUSH_TABS, LAUNCHER_COMMANDS, NEEDS_NETWORK, PHONE_CTRL_WIDTH, PHONE_TAB_MIN_WIDTH, PRIMARY_TAB_IDS, RIGHT_TABS, SLOT_PITCH, TAB_MIN_PITCH, tabOf, tabSlots, visibleTabs } from "./tabs";

const ids: RightTab[] = ["diff", "file:a", "browser", "activity", "review", "tools"];

it("exposes the 8 built-in tabs, primary tabs, network requirements, and launcher commands", () => {
  expect(PRIMARY_TAB_IDS).toEqual(["diff", "terminal", "browser", "review"]);
  expect(RIGHT_TAB_IDS.slice(0, PRIMARY_TAB_IDS.length)).toEqual(PRIMARY_TAB_IDS);
  expect(RIGHT_TABS.map((tab) => tab.id)).toEqual(RIGHT_TAB_IDS);
  expect(tabOf("diff").label).toBe("Changes");
  expect(tabOf("terminal").label).toBe("Terminal");
  expect(tabOf("browser").label).toBe("Browser");
  expect(tabOf("review").label).toBe("Review");
  expect(tabOf("activity").label).toBe("Activity");
  expect(tabOf("tools").label).toBe("Tools");
  expect(NEEDS_NETWORK).toEqual(["browser"]);
  expect(LAUNCHER_COMMANDS).toEqual({
    diff: "diff.toggle",
    terminal: "terminal.toggle",
    browser: "preview.toggle",
  });
});

it("counts slots from the room using 92px labelled tabs and 28px controls", () => {
  expect(TAB_MIN_PITCH).toBe(92);
  expect(CTRL_PITCH).toBe(28);
  expect(SLOT_PITCH).toBe(92);
  // Three tabs + "+" need 3 * 92 + 28 = 304px of room; 303px overflows one into "...".
  expect(tabSlots(304, 3)).toBe(3);
  expect(tabSlots(303, 3)).toBe(2);
  expect(tabSlots(0, 5)).toBe(1);
});

it("adjusts slot and control pitch when given a wider strip gap such as 8px on phone/coarse", () => {
  // With gap = 8: tab pitch = 98px (90 + 8), control pitch = 34px (26 + 8).
  // 3 tabs + "+" need 3 * 98 + 34 = 328px; 327px overflows one into "...": floor((327 - 86) / 98) = 2.
  expect(tabSlots(328, 3, 8)).toBe(3);
  expect(tabSlots(327, 3, 8)).toBe(2);
  expect(tabSlots(304, 3, 8)).toBe(2);
  expect(tabSlots(0, 5, 8)).toBe(1);
});

it("marks full-bleed self-padded tabs in FLUSH_TABS and leaves padded tabs out", () => {
  for (const id of ["terminal", "browser", "crew", "diff"] as const) {
    expect(FLUSH_TABS.has(id)).toBe(true);
  }
  for (const id of ["activity", "tools", "devices", "review"] as const) {
    expect(FLUSH_TABS.has(id)).toBe(false);
  }
});

it("matches slot math across 320, 380, and 536px widths: room is width less 2px border, 16px padding and 58px of end buttons", () => {
  const room = (width: number) => width - 2 - 16 - 58;
  // 380px fits 2 labelled tabs without overflow (4+ fold into "..."); 536px fits 4 labelled tabs without overflow.
  expect(tabSlots(room(380), 2)).toBe(2);
  expect(tabSlots(room(380), 4)).toBe(2);
  expect(tabSlots(room(536), 4)).toBe(4);
  // 320px with 5 tabs overflows into "...": 244 - 74 = 170 -> one labelled tab.
  expect(tabSlots(room(320), 5)).toBe(1);
  // Six tabs + "+" need 6 * 92 + 28 = 580px of room (+ 76px = 656px panel width).
  expect(tabSlots(room(655), 6)).toBe(5);
  expect(tabSlots(room(656), 6)).toBe(6);
});

it("shows the first tabs that fit, and the open one in the last slot when it is hidden", () => {
  expect(visibleTabs(ids, null, null, 3)).toMatchObject({ shown: ["diff", "file:a", "browser"], hidden: ["activity", "review", "tools"], holder: null });
  expect(visibleTabs(ids, "review", null, 3)).toMatchObject({ shown: ["diff", "file:a", "review"], hidden: ["browser", "activity", "tools"], holder: "review" });
});

it("keeps a tab picked from the menu in the last slot until the width has room for every tab", () => {
  expect(visibleTabs(ids, "diff", "review", 3).shown).toEqual(["diff", "file:a", "review"]);
  expect(visibleTabs(ids, "diff", "review", 6).shown).toEqual(ids);
});

it("never changes a slot when a visible tab is activated", () => {
  const seen = ids.map((open) => visibleTabs(ids, open, null, 4).shown.slice(0, 3));
  // Activating the first three leaves their positions alone.
  expect(seen.slice(0, 3).every((slots) => slots.join() === "diff,file:a,browser")).toBe(true);
});

it("does not take the last slot from the open tab for a tab picked earlier", () => {
  const result = visibleTabs(ids, "browser", "activity", 3);
  expect(result.shown).toEqual(["diff", "file:a", "browser"]);
  expect(result.holder).toBeNull();
});

it("folds mobile and overlay strips with 96px tabs and 44px controls so 0px overflows across 390, 360, 320, and 600px", () => {
  const pitches = { tabMinWidth: PHONE_TAB_MIN_WIDTH, addWidth: PHONE_CTRL_WIDTH, moreWidth: PHONE_CTRL_WIDTH };
  const gap = 4;
  // Minimum rendered width of the strip for `slots` visible tabs and `folded` overflow button.
  const usedWidth = (slots: number, count: number, endWidth: number) => {
    const folded = slots < count;
    const tabsWidth = slots * PHONE_TAB_MIN_WIDTH + Math.max(0, slots - 1) * 2 + 4;
    return 12 + tabsWidth + (folded ? gap + PHONE_CTRL_WIDTH : 0) + gap + PHONE_CTRL_WIDTH + endWidth;
  };
  const cases = [
    { label: "390px sheet with 3 tabs", width: 390, count: 3, endWidth: 55, expectSlots: 2 },
    { label: "360px sheet with 4 tabs", width: 360, count: 4, endWidth: 55, expectSlots: 1 },
    { label: "320px sheet with 4 tabs", width: 320, count: 4, endWidth: 55, expectSlots: 1 },
    // At 600px overlay, panel max-width is 60vw = 360px and .ctx-end holds Maximise + Close (103px).
    { label: "600px overlay with 2 tabs", width: 360, count: 2, endWidth: 103, expectSlots: 1 },
  ];
  for (const item of cases) {
    const room = item.width - 16 - item.endWidth;
    const slots = tabSlots(room, item.count, gap, pitches);
    expect(slots, item.label).toBe(item.expectSlots);
    expect(usedWidth(slots, item.count, item.endWidth), item.label).toBeLessThanOrEqual(item.width);
  }
});

it("always shows the open tab, once and within the slots, for every width, open tab and earlier pick", () => {
  for (let slots = 1; slots <= ids.length + 1; slots++) {
    for (const active of ids) {
      for (const promoted of [null, ...ids]) {
        const { shown, hidden } = visibleTabs(ids, active, promoted, slots);
        expect(shown).toContain(active);
        expect(new Set(shown).size).toBe(shown.length);
        expect(shown.length).toBe(Math.min(slots, ids.length));
        expect([...shown, ...hidden].sort()).toEqual([...ids].sort());
      }
    }
  }
});
