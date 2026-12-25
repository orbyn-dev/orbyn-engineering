import { act, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { TrailWindow } from "./TrailWindow";

it("mounts only nearby pages of a large trail and releases rows on collapse", () => {
  const observers: IntersectionObserverCallback[] = [];
  class Observer {
    constructor(callback: IntersectionObserverCallback) { observers.push(callback); }
    observe() {}
    disconnect() {}
  }
  vi.stubGlobal("IntersectionObserver", Observer);
  try {
    const items = Array.from({ length: 5000 }, (_, i) => ({ key: String(i) }));
    const trail = (open: boolean) => <TrailWindow items={items} open={open} rowHeight={26}
      render={({ key }) => <button key={key}>{key}</button>} />;
    const view = render(trail(true));
    expect(view.container.querySelectorAll("button")).toHaveLength(24);
    act(() => observers.at(-1)!([{ isIntersecting: true } as IntersectionObserverEntry], {} as IntersectionObserver));
    expect(view.container.textContent).toContain("4999");
    view.rerender(trail(false));
    expect(view.container.querySelector("button")).toBeNull();
  } finally {
    vi.unstubAllGlobals();
  }
});
