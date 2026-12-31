/**
 * `useRouteFocus` (app/shell/focus.ts): focus follows the screen, and what opened Settings is recorded
 * as the route enters it. Settings' screen is a chunk of its own, so the route is Settings before the
 * screen is on the page; the wait in between is exactly when tabbing moves the keyboard. These tests
 * drive the hook's own ordering with real DOM focus, because that ordering is the behavior.
 */
import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useRouteFocus } from "./focus";

const added: HTMLElement[] = [];
const restorers: Array<() => void> = [];
afterEach(() => {
  for (const restore of restorers.splice(0).reverse()) restore();
  for (const element of added.splice(0)) element.remove();
  document.documentElement.scrollTop = 0;
  document.body.scrollTop = 0;
  vi.restoreAllMocks();
});

function stubWindowProp<K extends keyof Window>(key: K, value: Window[K]) {
  const previous = Object.getOwnPropertyDescriptor(window, key);
  Object.defineProperty(window, key, { configurable: true, writable: true, value });
  restorers.push(() => {
    if (previous) Object.defineProperty(window, key, previous);
    else delete (window as unknown as Record<string, unknown>)[key as string];
  });
}

function rect(partial: Partial<DOMRect>): DOMRect {
  return {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
    top: 0,
    right: 0,
    bottom: 0,
    left: 0,
    toJSON: () => ({}),
    ...partial,
  };
}

/** The routed screen's page, whose title takes the focus when the screen is ready. */
function screen(title: string): HTMLElement {
  const root = document.createElement("main");
  const heading = document.createElement("h1");
  heading.setAttribute("data-page-title", "");
  heading.tabIndex = -1;
  heading.textContent = title;
  root.append(heading);
  document.body.append(root);
  added.push(root);
  return root;
}

/** A control on the page, as a keyboard reaches it. */
function control(label: string): HTMLButtonElement {
  const button = document.createElement("button");
  button.textContent = label;
  document.body.append(button);
  added.push(button);
  return button;
}

it("records the Settings opener as the route enters it, not once the screen arrives", () => {
  const main = screen("Screen title");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/threads/t-1", name: "thread", ready: true, covered: "#/threads/t-1" } },
  );
  // A person on the thread page, on the control they are about to open Settings from.
  const opener = control("Open settings");
  const tabbedTo = control("Another control");
  act(() => opener.focus());
  expect(document.activeElement).toBe(opener);

  // Settings is chosen while its first chunk is still arriving: the route is Settings, the screen is not
  // on the page, and the ready gate holds the focus where it is.
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/threads/t-1" });
  expect(document.activeElement).toBe(opener);

  // Tabbing during that wait moves the keyboard on, which is the state the opener must survive.
  act(() => tabbedTo.focus());
  expect(document.activeElement).toBe(tabbedTo);

  // The chunk arrives: the screen takes the focus, and what opened it is still the control it was.
  view.rerender({ key: "#/settings", name: "settings", ready: true, covered: "#/threads/t-1" });
  expect(document.activeElement?.textContent).toBe("Screen title");

  // Closing Settings returns to that control, never to the one the tab reached during the wait.
  view.rerender({ key: "#/threads/t-1", name: "thread", ready: true, covered: "#/threads/t-1" });
  expect(document.activeElement).toBe(opener);
});

it("returns to the Settings opener when a close lands before its screen arrived", () => {
  const main = screen("Screen title");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/threads/t-1", name: "thread", ready: true, covered: "#/threads/t-1" } },
  );
  const opener = control("Open settings");
  const tabbedTo = control("Another control");
  act(() => opener.focus());

  // Settings is chosen from the control while its first chunk is still arriving.
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/threads/t-1" });
  // Tabbing during that wait moves the keyboard to a control the shell keeps on every page.
  act(() => tabbedTo.focus());
  expect(document.activeElement).toBe(tabbedTo);

  // Escape closes Settings before its screen arrived: the page it covered is the page showing again, and
  // the wait moved nothing, so the focus goes back to what opened Settings rather than staying on the tab.
  view.rerender({ key: "#/threads/t-1", name: "thread", ready: true, covered: "#/threads/t-1" });
  expect(document.activeElement).toBe(opener);
});

it("records the page Settings covers, not the last page focus completed on", () => {
  const main = screen("Screen title");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/usage", name: "usage", ready: true, covered: "#/usage" } },
  );
  const opener = control("Open settings");
  act(() => opener.focus());

  // Skills is chosen and its chunk is still arriving: Skills is the page on the page, Usage is the last
  // page focus completed on, and Settings opens from a control that stays on screen throughout.
  view.rerender({ key: "#/skills", name: "skills", ready: false, covered: "#/skills" });
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/skills" });
  view.rerender({ key: "#/settings", name: "settings", ready: true, covered: "#/skills" });
  expect(document.activeElement?.textContent).toBe("Screen title");

  // Closing Settings returns to that control: it names the page underneath, which is the page showing.
  view.rerender({ key: "#/skills", name: "skills", ready: true, covered: "#/skills" });
  expect(document.activeElement).toBe(opener);
});

it("keeps the Settings opener when the close lands before either screen is ready", () => {
  const main = screen("Screen title");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/usage", name: "usage", ready: true, covered: "#/usage" } },
  );
  // The control that opened Settings, on the page Settings covers.
  const opener = control("Open settings");
  const tabbedTo = control("Another control");
  act(() => opener.focus());

  // Skills is chosen and its chunk is still arriving; Settings opens over it while its own chunk is
  // arriving too, so neither screen is on the page.
  view.rerender({ key: "#/skills", name: "skills", ready: false, covered: "#/skills" });
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/skills" });
  // Tabbing during that wait moves the keyboard to a control the shell keeps on every page.
  act(() => tabbedTo.focus());
  expect(document.activeElement).toBe(tabbedTo);

  // Escape closes Settings before either screen arrived. The page it covered is still arriving, so the
  // focus cannot go back yet, but the opener it was opened from has to survive the wait.
  view.rerender({ key: "#/skills", name: "skills", ready: false, covered: "#/skills" });
  expect(document.activeElement).toBe(tabbedTo);

  // Skills arrives: the focus returns to what opened Settings on that page, not to the tab the wait
  // reached and not to the page title.
  view.rerender({ key: "#/skills", name: "skills", ready: true, covered: "#/skills" });
  expect(document.activeElement).toBe(opener);
});

it("drops the kept opener when the covered page is left before it arrives", () => {
  const main = screen("Screen title");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/usage", name: "usage", ready: true, covered: "#/usage" } },
  );
  const opener = control("Open settings");
  const tabbedTo = control("Another control");
  act(() => opener.focus());

  // Settings opens over Skills while neither screen is ready, and closes back onto Skills the same way.
  view.rerender({ key: "#/skills", name: "skills", ready: false, covered: "#/skills" });
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/skills" });
  act(() => tabbedTo.focus());
  view.rerender({ key: "#/skills", name: "skills", ready: false, covered: "#/skills" });

  // Another page is chosen before Skills arrived: the opener belonged to Skills, so nothing may restore
  // it, and the page that does arrive takes the focus itself.
  view.rerender({ key: "#/pulls", name: "pulls", ready: false, covered: "#/pulls" });
  view.rerender({ key: "#/pulls", name: "pulls", ready: true, covered: "#/pulls" });
  expect(document.activeElement).not.toBe(opener);
  expect(document.activeElement?.textContent).toBe("Screen title");
});

it("spends the first focus handoff when it restores an opener on a cold load", () => {
  const main = screen("Screen title");
  // The shell's `#main` is focusable, so a skip past the title lands on the page itself.
  main.tabIndex = -1;
  const ref = { current: main };
  // A cold load: the first screen's chunk is still arriving, so nothing on it can take the focus yet.
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/usage", name: "usage", ready: false, covered: "#/usage" } },
  );
  const opener = control("Open settings");
  act(() => opener.focus());

  // Settings opens and closes before either screen paints, so its opener waits for the page it covered.
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/usage" });
  view.rerender({ key: "#/usage", name: "usage", ready: false, covered: "#/usage" });
  // Usage arrives: the opener is handed back, and that is the first handoff this load has made.
  view.rerender({ key: "#/usage", name: "usage", ready: true, covered: "#/usage" });
  expect(document.activeElement).toBe(opener);

  // That handoff is spent, so a destination chosen afterwards takes its own title like every later page;
  // it must not still be treated as the first, where the title is skipped and the page itself takes focus.
  view.rerender({ key: "#/pulls", name: "pulls", ready: true, covered: "#/pulls" });
  expect(document.activeElement).toBe(main.querySelector("[data-page-title]"));
});

it("hands focus to a page the route left and returned to while it was loading", () => {
  const usage = screen("Screen title");
  const ref = { current: usage };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/usage", name: "usage", ready: true, covered: "#/usage" } },
  );
  // The person moves to the navigation control they use to change pages.
  const nav = control("Skills");
  act(() => nav.focus());
  expect(document.activeElement).toBe(nav);

  // Skills is chosen while its chunk is still arriving, so nothing on it can take the focus yet.
  view.rerender({ key: "#/skills", name: "skills", ready: false, covered: "#/skills" });
  expect(document.activeElement).toBe(nav);

  // Back to Usage, whose screen mounts again and reports itself one commit after the route moved, as a
  // re-mounted screen does. The departure has to outlive that wait, so the page still follows the route
  // the second time instead of the return being read as the page that never changed.
  const remounted = screen("Screen title");
  usage.remove();
  ref.current = remounted;
  view.rerender({ key: "#/usage", name: "usage", ready: false, covered: "#/usage" });
  expect(document.activeElement).toBe(nav);
  view.rerender({ key: "#/usage", name: "usage", ready: true, covered: "#/usage" });
  expect(document.activeElement).toBe(remounted.querySelector("[data-page-title]"));
});

it("hands focus to a page the route left that shares its name", () => {
  const thread = screen("Screen title");
  const ref = { current: thread };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/threads/t-1", name: "thread", ready: true, covered: "#/threads/t-1" } },
  );
  const nav = control("Another thread");
  act(() => nav.focus());

  // Another thread is chosen before its data arrives: the page name is unchanged, the address is not.
  view.rerender({ key: "#/threads/t-2", name: "thread", ready: false, covered: "#/threads/t-2" });
  expect(document.activeElement).toBe(nav);

  // Back to the first thread: the name never changed, so only the address says the page moved.
  const remounted = screen("Screen title");
  thread.remove();
  ref.current = remounted;
  view.rerender({ key: "#/threads/t-1", name: "thread", ready: false, covered: "#/threads/t-1" });
  view.rerender({ key: "#/threads/t-1", name: "thread", ready: true, covered: "#/threads/t-1" });
  expect(document.activeElement).toBe(remounted.querySelector("[data-page-title]"));
});

it("keeps the focus where it was given when the same page only becomes ready", () => {
  const usage = screen("Screen title");
  const ref = { current: usage };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/usage", name: "usage", ready: true, covered: "#/usage" } },
  );
  // The phone's sheet closed over the same page: the route never changed, so nothing moved and the focus
  // stays where it was given (the title bar button, or the sheet's own Close).
  const given = control("Close");
  act(() => given.focus());
  view.rerender({ key: "#/usage", name: "usage", ready: false, covered: "#/usage" });
  view.rerender({ key: "#/usage", name: "usage", ready: true, covered: "#/usage" });
  expect(document.activeElement).toBe(given);
});

it("records a second opener after a session that ended before its screen arrived", () => {
  const main = screen("Screen title");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/usage", name: "usage", ready: true, covered: "#/usage" } },
  );
  const first = control("Open settings");
  const second = control("Open settings again");

  // Settings is chosen from the first control while its chunk is arriving.
  act(() => first.focus());
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/usage" });
  // The person leaves Settings before that first chunk arrives, so the session never completed.
  view.rerender({ key: "#/usage", name: "usage", ready: false, covered: "#/usage" });

  // Opening it again from another control must record that control, not keep the abandoned one.
  act(() => second.focus());
  view.rerender({ key: "#/settings", name: "settings", ready: false, covered: "#/usage" });
  view.rerender({ key: "#/settings", name: "settings", ready: true, covered: "#/usage" });
  view.rerender({ key: "#/usage", name: "usage", ready: true, covered: "#/usage" });
  expect(document.activeElement).toBe(second);
});

it("leaves a row the page revealed and focused (data-focus-kept) alone when the screen turns ready after it", () => {
  const main = screen("Screen title");
  const row = document.createElement("div");
  row.tabIndex = -1;
  row.setAttribute("data-focus-kept", "true");
  main.append(row);
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/settings/appearance", name: "settings", ready: false, covered: "#/threads/t-1" } },
  );
  act(() => row.focus());
  view.rerender({ key: "#/settings/appearance", name: "settings", ready: true, covered: "#/threads/t-1" });
  expect(document.activeElement).toBe(row);
});

it("still takes the title when the focused thing on the page was not put there by a reveal", () => {
  const main = screen("Screen title");
  const other = document.createElement("div");
  other.tabIndex = -1;
  main.append(other);
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/settings/a", name: "settings", ready: true, covered: "#/threads/t-1" } },
  );
  act(() => other.focus());
  view.rerender({ key: "#/settings/b", name: "settings", ready: true, covered: "#/threads/t-1" });
  expect(document.activeElement).toBe(main.querySelector("h1"));
});

it("the first screen does not take the focus from a control the person already focused while its chunk was arriving", () => {
  const main = screen("Screen title");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/new", name: "new", ready: false, covered: "#/new" } },
  );
  const row = control("A thread row in the sidebar");
  act(() => row.focus());
  view.rerender({ key: "#/new", name: "new", ready: true, covered: "#/new" });
  expect(document.activeElement).toBe(row);
});

it("the first screen still takes the focus when nothing had it", () => {
  const main = screen("Screen title");
  main.tabIndex = -1;
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/new", name: "new", ready: false, covered: "#/new" } },
  );
  view.rerender({ key: "#/new", name: "new", ready: true, covered: "#/new" });
  expect(document.activeElement).toBe(main);
});

it("resets main and document scroll on forward route and tab navigation while focusing the heading", () => {
  const main = screen("Report");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/crew/report", name: "crew", ready: true, covered: "#/crew/report" } },
  );

  const scrollToSpy = vi.fn((_x?: number | ScrollToOptions, _y?: number) => {});
  stubWindowProp("scrollTo", scrollToSpy);
  stubWindowProp("scrollY", 187);
  main.scrollTop = 140;
  document.documentElement.scrollTop = 187;
  document.body.scrollTop = 24;

  view.rerender({ key: "#/crew/escapes", name: "crew", ready: true, covered: "#/crew/escapes" });

  expect(document.activeElement).toBe(main.querySelector("[data-page-title]"));
  expect(main.scrollTop).toBe(0);
  expect(document.documentElement.scrollTop).toBe(0);
  expect(document.body.scrollTop).toBe(0);
  if (document.scrollingElement) expect(document.scrollingElement.scrollTop).toBe(0);
  expect(scrollToSpy).toHaveBeenCalledWith(0, 0);
});

it("resets document scrollTop even when window.scrollTo throws", () => {
  const main = screen("Escapes");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/crew/escapes", name: "crew", ready: true, covered: "#/crew/escapes" } },
  );

  const throwingScrollTo = vi.fn((_x?: number | ScrollToOptions, _y?: number) => {
    throw new Error("Not implemented: window.scrollTo");
  });
  stubWindowProp("scrollTo", throwingScrollTo);
  stubWindowProp("scrollY", 211);
  main.scrollTop = 96;
  document.documentElement.scrollTop = 211;

  expect(() => {
    view.rerender({ key: "#/crew/possible", name: "crew", ready: true, covered: "#/crew/possible" });
  }).not.toThrow();
  expect(throwingScrollTo).toHaveBeenCalledWith(0, 0);
  expect(main.scrollTop).toBe(0);
  expect(document.documentElement.scrollTop).toBe(0);
});

it("skips window.scrollTo when window.scrollY is 0 and preserves window.scrollX when scrollY is positive", () => {
  const main = screen("Report");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/crew/report", name: "crew", ready: true, covered: "#/crew/report" } },
  );

  const scrollToSpy = vi.fn((_x?: number | ScrollToOptions, _y?: number) => {});
  stubWindowProp("scrollTo", scrollToSpy);
  document.documentElement.scrollTop = 187;

  view.rerender({ key: "#/crew/escapes", name: "crew", ready: true, covered: "#/crew/escapes" });
  expect(document.documentElement.scrollTop).toBe(0);
  expect(scrollToSpy).not.toHaveBeenCalled();

  stubWindowProp("scrollY", 187);
  stubWindowProp("scrollX", 24);
  view.rerender({ key: "#/crew/possible", name: "crew", ready: true, covered: "#/crew/possible" });
  expect(scrollToSpy).toHaveBeenCalledWith(24, 0);
});

it("reveals the focused heading when it remains above or below the viewport after scroll reset", () => {
  const main = screen("Possible");
  const heading = main.querySelector<HTMLElement>("[data-page-title]")!;
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/crew/escapes", name: "crew", ready: true, covered: "#/crew/escapes" } },
  );

  stubWindowProp("innerHeight", 640);
  const scrollIntoView = vi.fn();
  heading.scrollIntoView = scrollIntoView;

  // Above viewport -> aligns to start so the heading is not clipped at the top.
  heading.getBoundingClientRect = vi.fn(() => rect({ top: -42, bottom: -10, height: 32, width: 280 }));
  view.rerender({ key: "#/crew/possible", name: "crew", ready: true, covered: "#/crew/possible" });
  expect(document.activeElement).toBe(heading);
  expect(scrollIntoView).toHaveBeenCalledTimes(1);
  expect(scrollIntoView).toHaveBeenLastCalledWith({ block: "start", inline: "nearest" });

  // Below viewport -> reveals with nearest alignment.
  heading.getBoundingClientRect = vi.fn(() => rect({ top: 620, bottom: 660, height: 40, width: 280 }));
  view.rerender({ key: "#/crew/report", name: "crew", ready: true, covered: "#/crew/report" });
  expect(scrollIntoView).toHaveBeenCalledTimes(2);
  expect(scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });

  // Inside viewport -> no extra scroll.
  heading.getBoundingClientRect = vi.fn(() => rect({ top: 48, bottom: 80, height: 32, width: 280 }));
  view.rerender({ key: "#/crew/escapes", name: "crew", ready: true, covered: "#/crew/escapes" });
  expect(scrollIntoView).toHaveBeenCalledTimes(2);

  // Zero-height rect (jsdom default) -> no scrollIntoView call.
  heading.getBoundingClientRect = vi.fn(() => rect({ top: 0, bottom: 0, height: 0, width: 0 }));
  view.rerender({ key: "#/crew/possible", name: "crew", ready: true, covered: "#/crew/possible" });
  expect(scrollIntoView).toHaveBeenCalledTimes(2);
});

it("preserves both main and document scroll when returning to #/crew/inbox with restored scroll", () => {
  const main = screen("Inbox");
  const heading = main.querySelector<HTMLElement>("[data-page-title]")!;
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/crew/report", name: "crew", ready: true, covered: "#/crew/report" } },
  );

  const scrollToSpy = vi.fn((_x?: number | ScrollToOptions, _y?: number) => {});
  stubWindowProp("scrollTo", scrollToSpy);
  stubWindowProp("scrollY", 187);
  stubWindowProp("innerHeight", 640);
  const scrollIntoView = vi.fn();
  heading.scrollIntoView = scrollIntoView;
  heading.getBoundingClientRect = vi.fn(() => rect({ top: -42, bottom: -10, height: 32, width: 280 }));

  main.scrollTop = 220;
  document.documentElement.scrollTop = 187;
  main.setAttribute("data-inbox-scroll-restored", "true");

  view.rerender({ key: "#/crew/inbox", name: "crew", ready: true, covered: "#/crew/inbox" });
  expect(main.scrollTop).toBe(220);
  expect(document.documentElement.scrollTop).toBe(187);
  expect(scrollToSpy).not.toHaveBeenCalled();
  expect(scrollIntoView).not.toHaveBeenCalled();

  view.rerender({ key: "#/crew/inbox?scope=all", name: "crew", ready: true, covered: "#/crew/inbox?scope=all" });
  expect(main.scrollTop).toBe(220);
  expect(document.documentElement.scrollTop).toBe(187);
  expect(scrollToSpy).not.toHaveBeenCalled();
  expect(scrollIntoView).not.toHaveBeenCalled();
});

it("does not reset main or document scroll when closing Settings to its opener", () => {
  const main = screen("Report");
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/crew/report", name: "crew", ready: true, covered: "#/crew/report" } },
  );

  const opener = control("Open settings");
  const openerScrollIntoView = vi.fn();
  opener.scrollIntoView = openerScrollIntoView;
  act(() => opener.focus());

  view.rerender({ key: "#/settings", name: "settings", ready: true, covered: "#/crew/report" });

  const scrollToSpy = vi.fn((_x?: number | ScrollToOptions, _y?: number) => {});
  stubWindowProp("scrollTo", scrollToSpy);
  stubWindowProp("scrollY", 187);
  main.scrollTop = 160;
  document.documentElement.scrollTop = 187;

  view.rerender({ key: "#/crew/report", name: "crew", ready: true, covered: "#/crew/report" });

  expect(document.activeElement).toBe(opener);
  expect(main.scrollTop).toBe(160);
  expect(document.documentElement.scrollTop).toBe(187);
  expect(scrollToSpy).not.toHaveBeenCalled();
  expect(openerScrollIntoView).not.toHaveBeenCalled();
});

it("does not reset main or document scroll when a revealed row keeps focus (data-focus-kept)", () => {
  const main = screen("Settings");
  const row = document.createElement("div");
  row.tabIndex = -1;
  row.setAttribute("data-focus-kept", "true");
  const rowScrollIntoView = vi.fn();
  row.scrollIntoView = rowScrollIntoView;
  main.append(row);
  const ref = { current: main };
  const view = renderHook(
    (props: { key: string; name: string; ready: boolean; covered: string }) =>
      useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
    { initialProps: { key: "#/settings/appearance", name: "settings", ready: false, covered: "#/threads/t-1" } },
  );

  const scrollToSpy = vi.fn((_x?: number | ScrollToOptions, _y?: number) => {});
  stubWindowProp("scrollTo", scrollToSpy);
  stubWindowProp("scrollY", 187);
  main.scrollTop = 160;
  document.documentElement.scrollTop = 187;
  act(() => row.focus());

  view.rerender({ key: "#/settings/appearance", name: "settings", ready: true, covered: "#/threads/t-1" });

  expect(document.activeElement).toBe(row);
  expect(main.scrollTop).toBe(160);
  expect(document.documentElement.scrollTop).toBe(187);
  expect(scrollToSpy).not.toHaveBeenCalled();
  expect(rowScrollIntoView).not.toHaveBeenCalled();
});
