import { fireEvent, render, waitFor } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import { SiteIcon } from "./SiteIcon";
import { useBrowserHistory } from "./browserHistory";

beforeEach(() => {
  localStorage.clear();
  useBrowserHistory.setState({ icons: [] });
});

it("remembers a declared icon and restores it when a tab has no icon yet", async () => {
  const tab = { url: "https://example.com/page", private: false, favicon_url: "https://example.com/icon.png" };
  const { container, rerender } = render(<SiteIcon tab={tab} />);
  fireEvent.load(container.querySelector("img")!);
  await waitFor(() => expect(useBrowserHistory.getState().icons).toHaveLength(1));
  rerender(<SiteIcon tab={{ ...tab, favicon_url: undefined }} />);
  expect(container.querySelector("img")?.src).toContain("/api/media/image?");
  expect(container.querySelector("img")?.src).toContain("example.com%2Ficon.png");
  fireEvent.error(container.querySelector("img")!);
  expect(container.querySelector("img")).toBeNull();
  expect(container.querySelector("svg")).not.toBeNull();
});

it("ignores a delayed icon load from a page the tab has already left", () => {
  const first = { url: "https://example.com/old", private: false, favicon_url: "https://example.com/old.png" };
  const second = { url: "https://example.com/new", private: false, favicon_url: "https://example.com/new.png" };
  const { container, rerender } = render(<SiteIcon tab={first} />);
  const old = container.querySelector("img")!;
  rerender(<SiteIcon tab={second} />);
  const current = container.querySelector("img")!;
  expect(current).not.toBe(old);
  // The old page's load arrives late: it must not rewrite the persisted history.
  fireEvent.load(old);
  expect(useBrowserHistory.getState().icons).toEqual([]);
  fireEvent.load(current);
  expect(useBrowserHistory.getState().icons).toEqual([
    { page: "https://example.com/new", icon: "https://example.com/new.png" },
  ]);
});

it("does not let a stale icon overwrite a newer icon for the same page", () => {
  const url = "https://example.com/page";
  const { container, rerender } = render(<SiteIcon tab={{ url, private: false, favicon_url: "https://example.com/old.png" }} />);
  const old = container.querySelector("img")!;
  rerender(<SiteIcon tab={{ url, private: false, favicon_url: "https://example.com/new.png" }} />);
  const current = container.querySelector("img")!;
  expect(current).not.toBe(old);
  fireEvent.load(old);
  expect(useBrowserHistory.getState().icons).toEqual([]);
  fireEvent.load(current);
  expect(useBrowserHistory.getState().icons).toEqual([{ page: url, icon: "https://example.com/new.png" }]);
});

it("ignores an icon load after the tab unmounts", () => {
  const { container, unmount } = render(<SiteIcon tab={{ url: "https://example.com/page", private: false, favicon_url: "https://example.com/icon.png" }} />);
  const image = container.querySelector("img")!;
  unmount();
  fireEvent.load(image);
  expect(useBrowserHistory.getState().icons).toEqual([]);
});

it("never remembers private icons or restores a public icon into a private tab", () => {
  const { rerender, container } = render(<SiteIcon tab={{ url: "https://example.com/", private: true, favicon_url: "https://example.com/private.png" }} />);
  fireEvent.load(container.querySelector("img")!);
  expect(useBrowserHistory.getState().icons).toEqual([]);
  useBrowserHistory.getState().remember("https://example.com/", "https://example.com/public.png");
  rerender(<SiteIcon tab={{ url: "https://example.com/", private: true }} />);
  expect(container.querySelector("img")).toBeNull();
  expect(localStorage.getItem("orbyn.browser-icons.v1")).not.toContain("private.png");
});
