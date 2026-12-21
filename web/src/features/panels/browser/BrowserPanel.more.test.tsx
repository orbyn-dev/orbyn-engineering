import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { setViewportWidth } from "../../../test-support";
import { BrowserPanel } from "./BrowserPanel";
import { useBrowserPanels } from "./browserPanels";
import { useUi } from "../../../product/state/ui";

class FakeSocket {
  onmessage: ((event: { data: string }) => void) | null = null;
  close() {}
}

beforeEach(() => {
  useBrowserPanels.setState({ moved: {} });
  useUi.setState({ toasts: [] });
  vi.stubGlobal("WebSocket", FakeSocket);
});

/** One open tab, with the posts the page sends recorded for the test to read. */
function serve(over: Partial<PreviewTab> = {}, clearFails: { count: number } = { count: 0 }, reloadFails = false) {
  const tab: PreviewTab = {
    id: "one", thread_id: "t", url: "http://localhost:5173/login", title: "Acme", control: "none", recording: false, viewers: 0,
    width: 1280, height: 800, can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system",
    mobile: false, private: false, profile: null, opened_by: "person", crashed: false, load: "idle", ...over,
  };
  const posts: { path: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (method === "POST") posts.push({ path, body: typeof init?.body === "string" ? JSON.parse(init.body) : undefined });
    if (path.endsWith("/clear") && clearFails.count > 0) {
      clearFails.count -= 1;
      return new Response(JSON.stringify({ error: "The profile is locked" }), { status: 500 });
    }
    if (path.endsWith("/reload") && reloadFails) return new Response(JSON.stringify({ error: "The page is gone" }), { status: 500 });
    const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? [tab] : {};
    return new Response(JSON.stringify(body), { status: 200 });
  });
  return posts;
}

/** The panel with its tab loaded and the more menu open. */
async function openMore() {
  const user = userEvent.setup();
  render(<BrowserPanel threadId="t" />);
  await screen.findAllByRole("tab");
  await user.click(screen.getByRole("button", { name: "More page actions" }));
  return { user, menu: await screen.findByRole("menu") };
}

describe("the Preview's more menu", () => {
  it("preview-more-menu: lists the menu's items in order, plain, with the last two in the danger colour and no Open DevTools", async () => {
    serve();
    const { menu } = await openMore();
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "Hard reload",
      "Zoom in",
      "Zoom out",
      "Actual size",
      "Appearance",
      "Show device toolbar",
      "Float over chat",
      "Move to another panel",
      "Open in separate window",
      "Clear cookies",
      "Clear cache",
    ]);
    // No key hints or icons beside the labels.
    expect(menu.querySelector(".menu-shortcut")).toBeNull();
    expect(menu.querySelector("svg:not(.menu-chev)")).toBeNull();
    expect(within(menu).getByRole("menuitem", { name: "Clear cookies" })).toHaveAttribute("data-destructive", "true");
    expect(within(menu).getByRole("menuitem", { name: "Clear cache" })).toHaveAttribute("data-destructive", "true");
    expect(within(menu).getByRole("menuitem", { name: "Hard reload" })).not.toHaveAttribute("data-destructive");
    expect(within(menu).getByRole("menuitem", { name: "Appearance" })).toHaveAttribute("aria-haspopup", "menu");
    expect(screen.queryByRole("menuitem", { name: /DevTools/ })).toBeNull();
  });

  it("preview-more-appearance: Appearance opens System, Light and Dark with the tab's choice marked, and a choice is sent for this tab", async () => {
    const posts = serve({ appearance: "dark" });
    const { user } = await openMore();
    await user.click(screen.getByRole("menuitem", { name: "Appearance" }));
    const submenu = await screen.findByRole("menu", { name: "Appearance" });
    expect(within(submenu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["System", "Light", "Dark"]);
    expect(within(submenu).getByRole("menuitem", { name: "Dark" })).toHaveAttribute("aria-current", "true");
    expect(within(submenu).getByRole("menuitem", { name: "System" })).not.toHaveAttribute("aria-current");
    await user.click(within(submenu).getByRole("menuitem", { name: "Light" }));
    await waitFor(() => expect(posts).toEqual([{ path: "/api/threads/t/previews/one/view", body: { appearance: "light" } }]));
  });

  it("preview-more-zoom: Zoom in, Zoom out and Actual size step the page 25% at a time", async () => {
    const posts = serve({ zoom: 1.25 });
    const { user, menu } = await openMore();
    expect(within(menu).getByRole("menuitem", { name: "Actual size" })).toBeEnabled();
    await user.click(within(menu).getByRole("menuitem", { name: "Zoom in" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    await user.click(screen.getByRole("button", { name: "More page actions" }));
    await user.click(await screen.findByRole("menuitem", { name: "Zoom out" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    await user.click(screen.getByRole("button", { name: "More page actions" }));
    await user.click(await screen.findByRole("menuitem", { name: "Actual size" }));
    await waitFor(() => expect(posts).toHaveLength(3));
    expect(posts.map((post) => post.path)).toEqual(Array(3).fill("/api/threads/t/previews/one/view"));
    expect(posts.map((post) => post.body)).toEqual([{ zoom: 1.5 }, { zoom: 1 }, { zoom: 1 }]);
  });

  it("preview-more-zoom: Actual size is disabled while the page is at 100%", async () => {
    serve({ zoom: 1 });
    const { menu } = await openMore();
    expect(within(menu).getByRole("menuitem", { name: "Actual size" })).toBeDisabled();
    expect(within(menu).getByRole("menuitem", { name: "Zoom in" })).toBeEnabled();
    expect(within(menu).getByRole("menuitem", { name: "Zoom out" })).toBeEnabled();
  });

  const clears = (posts: { path: string }[]) => posts.filter((post) => post.path.endsWith("/clear"));
  const toasts = () => useUi.getState().toasts;

  it("preview-more-clear-confirm: Clear cookies asks first, with the profile named and the page reload said, and sends nothing until confirmed", async () => {
    const posts = serve();
    const { user, menu } = await openMore();
    await user.click(within(menu).getByRole("menuitem", { name: "Clear cookies" }));
    const dialog = await screen.findByRole("dialog", { name: "Clear cookies for this preview?" });
    expect(within(dialog).getByText("Signs out this preview profile by clearing its cookies, then reloads. Other profiles and your browser aren’t affected.")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    expect(clears(posts)).toEqual([]);
    await user.click(within(dialog).getByRole("button", { name: "Clear cookies" }));
    await waitFor(() => expect(clears(posts)).toEqual([{ path: "/api/threads/t/previews/one/clear", body: { cookies: true } }]));
  });

  it("preview-more-clear-confirm: Clear cache has its own dialog and sends only the cache", async () => {
    const posts = serve();
    const { user, menu } = await openMore();
    await user.click(within(menu).getByRole("menuitem", { name: "Clear cache" }));
    const dialog = await screen.findByRole("dialog", { name: "Clear cache for this preview?" });
    expect(within(dialog).getByText(/Clears cached files for this preview profile and reloads/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Other profiles and your browser aren’t affected/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Clear cache" }));
    await waitFor(() => expect(clears(posts)).toEqual([{ path: "/api/threads/t/previews/one/clear", body: { cache: true } }]));
  });

  it("preview-more-clear-confirm: Cancel closes the dialog and clears nothing", async () => {
    const posts = serve();
    const { user, menu } = await openMore();
    await user.click(within(menu).getByRole("menuitem", { name: "Clear cookies" }));
    const dialog = await screen.findByRole("dialog", { name: "Clear cookies for this preview?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(clears(posts)).toEqual([]);
    expect(toasts()).toEqual([]);
  });

  it("preview-more-clear-done: a cleared profile says what was cleared and that the page reloaded", async () => {
    serve();
    const { user, menu } = await openMore();
    await user.click(within(menu).getByRole("menuitem", { name: "Clear cookies" }));
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Clear cookies" }));
    await waitFor(() => expect(toasts().map((toast) => toast.text)).toEqual(["Cookies cleared · the page reloaded"]));
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.click(screen.getByRole("button", { name: "More page actions" }));
    await user.click(await screen.findByRole("menuitem", { name: "Clear cache" }));
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Clear cache" }));
    await waitFor(() => expect(toasts().map((toast) => toast.text)).toContain("Cache cleared · the page reloaded"));
  });

  it("preview-more-clear-done: the page is really reloaded after a clear, so the toast tells the truth", async () => {
    const posts = serve();
    const { user, menu } = await openMore();
    await user.click(within(menu).getByRole("menuitem", { name: "Clear cookies" }));
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Clear cookies" }));
    await waitFor(() => expect(toasts().map((toast) => toast.text)).toEqual(["Cookies cleared · the page reloaded"]));
    const sent = posts.map((post) => post.path.replace("/api/threads/t/previews/one", "")).filter((path) => path === "/clear" || path === "/reload");
    expect(sent).toEqual(["/clear", "/reload"]);
    expect(posts.find((post) => post.path.endsWith("/reload"))?.body).toEqual({ hard: false });
  });

  it("preview-more-clear-done: a clear whose reload failed does not claim the page reloaded", async () => {
    serve({}, { count: 0 }, true);
    const { user, menu } = await openMore();
    await user.click(within(menu).getByRole("menuitem", { name: "Clear cookies" }));
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Clear cookies" }));
    await waitFor(() => expect(toasts()).toHaveLength(1));
    expect(toasts()[0]!.text).toMatch(/^Cookies cleared · reload the page to see it/);
    expect(toasts()[0]!.text).not.toMatch(/the page reloaded/);
  });

  it("preview-more-clear-done: a failed clear gives a failed toast with the reason and Try again, which clears again", async () => {
    const posts = serve({}, { count: 1 });
    const { user, menu } = await openMore();
    await user.click(within(menu).getByRole("menuitem", { name: "Clear cookies" }));
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Clear cookies" }));
    await waitFor(() => expect(toasts()).toHaveLength(1));
    const [failed] = toasts();
    expect(failed).toMatchObject({ kind: "failed", action: { label: "Try again" } });
    expect(failed!.text).toMatch(/^Couldn't clear cookies\. /);
    expect(failed!.text).not.toMatch(/reloaded/);
    expect(posts.some((post) => post.path.endsWith("/reload"))).toBe(false);
    failed!.action!.run();
    await waitFor(() => expect(toasts().map((toast) => toast.text)).toContain("Cookies cleared · the page reloaded"));
    expect(clears(posts)).toHaveLength(2);
  });

  it("preview-more-narrow: opens the More menu and Appearance submenu in a 320 px viewport with viewport-clamped CSS", async () => {
    const priorWidth = window.innerWidth;
    setViewportWidth(320);
    try {
      serve();
      const { user, menu } = await openMore();
      expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
        "Hard reload",
        "Zoom in",
        "Zoom out",
        "Actual size",
        "Appearance",
        "Show device toolbar",
        "Float over chat",
        "Move to another panel",
        "Open in separate window",
        "Clear cookies",
        "Clear cache",
      ]);
      await user.click(within(menu).getByRole("menuitem", { name: "Appearance" }));
      const submenu = await screen.findByRole("menu", { name: "Appearance" });
      expect(within(submenu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["System", "Light", "Dark"]);
      const popoversCss = readFileSync(join(process.cwd(), "src/product/ui/styles/popovers-toasts.css"), "utf8");
      expect(popoversCss).toMatch(/\.popup-menu\s*\{[^}]*max-width:\s*min\(320px,\s*calc\(100vw - 16px\)\);/s);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
    }
  });
});
