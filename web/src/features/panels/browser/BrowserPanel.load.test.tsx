import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { BrowserPanel } from "./BrowserPanel";
import { useBrowserPanels } from "./browserPanels";

class FakeSocket {
  onmessage: ((event: { data: string }) => void) | null = null;
  close() {}
}

beforeEach(() => {
  useBrowserPanels.setState({ moved: {} });
  vi.stubGlobal("WebSocket", FakeSocket);
});

const REFUSED = "Nothing is listening on this port. The dev server may have stopped.";

/** One open tab, with the posts the page sends recorded for the test to read. */
function serve(over: Partial<PreviewTab> = {}) {
  const tab: PreviewTab = {
    id: "one", thread_id: "t", url: "http://localhost:5173/", title: "", control: "none", recording: false, viewers: 0,
    width: 1280, height: 800, can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system",
    mobile: false, private: false, profile: null, opened_by: "person", crashed: false, load: "idle", ...over,
  };
  const posts: { path: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (method === "POST") posts.push({ path, body: typeof init?.body === "string" ? JSON.parse(init.body) : undefined });
    const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? [tab] : {};
    return new Response(JSON.stringify(body), { status: 200 });
  });
  return posts;
}

describe("the Preview's load state", () => {
  it("x-browser-loading: a load that outlasts 400 ms shows the address with Stop, and Stop is sent for this tab", async () => {
    const posts = serve({ load: "loading" });
    const user = userEvent.setup();
    render(<BrowserPanel threadId="t" />);
    await screen.findAllByRole("tab");
    // A quick load draws nothing: the indicator waits for the delay.
    expect(screen.queryByRole("button", { name: "Stop loading" })).toBeNull();
    const stop = await screen.findByRole("button", { name: "Stop loading" });
    expect(screen.getByRole("status", { name: "Loading" })).toHaveTextContent("Loading localhost:5173");
    await user.click(stop);
    await waitFor(() => expect(posts.some((post) => post.path.endsWith("/previews/one/stop"))).toBe(true));
  });

  it("x-browser-loading: a page that is not loading draws no indicator", async () => {
    serve({ load: "idle" });
    render(<BrowserPanel threadId="t" />);
    await screen.findAllByRole("tab");
    await new Promise((resolve) => setTimeout(resolve, 600));
    expect(screen.queryByRole("button", { name: "Stop loading" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Page didn’t load" })).toBeNull();
  });

  it("x-browser-error: a failed load says Can’t reach the address with its reason and offers Reload only", async () => {
    const posts = serve({
      load: "failed",
      load_error: { url: "http://localhost:5173/", code: "net::ERR_CONNECTION_REFUSED", reason: REFUSED },
    });
    const user = userEvent.setup();
    render(<BrowserPanel threadId="t" />);
    const card = await screen.findByRole("region", { name: "Page didn’t load" });
    expect(within(card).getByRole("heading", { name: "Can’t reach localhost:5173" })).toBeInTheDocument();
    expect(within(card).getByText(REFUSED)).toBeInTheDocument();
    // Only Reload: no start-the-server action, no details toggle.
    expect(within(card).getAllByRole("button").map((button) => button.textContent)).toEqual(["Reload"]);
    expect(screen.queryByText(/npm run dev/)).toBeNull();
    await user.click(within(card).getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(posts.find((post) => post.path.endsWith("/previews/one/navigate"))?.body).toEqual({ url: "http://localhost:5173/" }));
  });

  it("x-browser-error: a failure whose address is not known says so and offers no Reload", async () => {
    serve({ load: "failed", load_error: { url: "", code: "net::ERR_FAILED", reason: "The page couldn’t be loaded." } });
    render(<BrowserPanel threadId="t" />);
    const card = await screen.findByRole("region", { name: "Page didn’t load" });
    expect(within(card).getByRole("heading", { name: "Can’t load this page" })).toBeInTheDocument();
    expect(within(card).queryByRole("button")).toBeNull();
  });

  it("resets private draft state when switching back to an existing non-private tab", async () => {
    let tabs: PreviewTab[] = [{
      id: "one", thread_id: "t", url: "http://localhost:5173/", title: "App", control: "none", recording: false, viewers: 0,
      width: 1280, height: 800, can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system",
      mobile: false, private: false, profile: null, opened_by: "person", crashed: false, load: "idle",
    }];
    const posts: { path: string; body: unknown }[] = [];
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "DELETE" && path.endsWith("/previews/one")) {
        tabs = [];
        return new Response(null, { status: 204 });
      }
      if (method === "POST") {
        const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        posts.push({ path, body });
        if (path.endsWith("/previews")) {
          const created = { ...tabs[0], id: "two", url: body.url, private: Boolean(body.private) } as PreviewTab;
          tabs = [created];
          return new Response(JSON.stringify(created), { status: 200 });
        }
      }
      const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? tabs : [];
      return new Response(JSON.stringify(body), { status: 200 });
    });
    const priorRecent = useUi.getState().recentUrls;
    useUi.setState({ recentUrls: ["http://localhost:4000/"] });
    try {
      const user = userEvent.setup();
      render(<BrowserPanel threadId="t" />);
      const existingTab = await screen.findByRole("tab", { name: "App" });
      await user.click(screen.getByRole("button", { name: "New private tab" }));
      // Private draft hides recent pages in StartView.
      expect(screen.queryByRole("list", { name: "Recent pages" })).toBeNull();

      // Switch back to the non-private tab, then close it so StartView mounts again.
      await user.click(existingTab);
      await user.click(screen.getByRole("button", { name: "Close App" }));

      // Because isPrivate was reset on tab switch, StartView shows Recent pages and opens non-private.
      expect(await screen.findByRole("list", { name: "Recent pages" })).toBeVisible();
      await user.click(screen.getByRole("button", { name: "http://localhost:4000/" }));
      await waitFor(() => expect(posts.find((post) => post.path.endsWith("/previews"))?.body).toMatchObject({
        url: "http://localhost:4000/",
        private: false,
      }));
    } finally {
      useUi.setState({ recentUrls: priorRecent });
    }
  });

  it("supports roving tabIndex, Arrow/Home/End nav, distinct Close labels, and focus return on browser tab close", async () => {
    const mk = (id: string, title: string, url: string): PreviewTab => ({
      id, thread_id: "t", url, title, control: "none", recording: false, viewers: 0, width: 1280, height: 800,
      can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system", mobile: false, private: false,
      profile: null, opened_by: "person", crashed: false, load: "idle",
    });
    let tabs: PreviewTab[] = [mk("one", "Alpha", "http://localhost:4001/"), mk("two", "Beta", "http://localhost:4002/")];
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if ((init?.method ?? "GET") === "DELETE") {
        tabs = tabs.filter((entry) => entry.id !== path.split("/").at(-1));
        return new Response(null, { status: 204 });
      }
      const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? tabs : [];
      return new Response(JSON.stringify(body), { status: 200 });
    });

    const user = userEvent.setup();
    render(<BrowserPanel threadId="t" />);
    const alpha = await screen.findByRole("tab", { name: "Alpha" });
    const beta = screen.getByRole("tab", { name: "Beta" });
    expect(alpha).toHaveAttribute("tabindex", "0");
    expect(beta).toHaveAttribute("tabindex", "-1");
    alpha.focus();
    await user.keyboard("{ArrowRight}");
    expect(beta).toHaveFocus();
    expect(beta).toHaveAttribute("tabindex", "0");
    await user.keyboard("{Home}");
    expect(alpha).toHaveFocus();
    await user.keyboard("{End}");
    expect(beta).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Close Alpha" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Beta" })).toHaveFocus());
    await user.click(screen.getByRole("button", { name: "Close Beta" }));
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Search or enter URL" })).toHaveFocus());
  });

  it("UX-539: focuses the new private address field on keyboard creation and preserves deliberate focus moves during loading", async () => {
    const mk = (id: string, title: string, url: string, priv = false): PreviewTab => ({
      id, thread_id: "t", url, title, control: "none", recording: false, viewers: 0, width: 1280, height: 800,
      can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system", mobile: false, private: priv,
      profile: null, opened_by: "person", crashed: false, load: "idle",
    });
    let tabs: PreviewTab[] = [mk("one", "Alpha", "http://localhost:4001/")];
    let releaseOpen: (() => void) | null = null;
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if ((init?.method ?? "GET") === "POST" && path.endsWith("/previews")) {
        const body = JSON.parse(String(init?.body ?? "{}"));
        if (releaseOpen === null && body.url === "http://localhost:4003/") {
          await new Promise<void>((resolve) => { releaseOpen = resolve; });
        }
        const created = mk(`priv-${tabs.length + 1}`, "Private", body.url, Boolean(body.private));
        tabs = [...tabs, created];
        return new Response(JSON.stringify(created), { status: 200 });
      }
      const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? tabs : [];
      return new Response(JSON.stringify(body), { status: 200 });
    });
    const priorRecent = useUi.getState().recentUrls;
    useUi.setState({ recentUrls: ["http://localhost:4001/"] });
    try {
      const user = userEvent.setup();
      render(
        <div>
          <button type="button">Outside control</button>
          <BrowserPanel threadId="t" inPanelHost />
        </div>,
      );
      const privBtn = await screen.findByRole("button", { name: "New private tab" });
      privBtn.focus();
      await user.keyboard("{Enter}");

      const address = screen.getByRole("combobox", { name: "Search or enter URL" });
      expect(address).toHaveFocus();
      expect(document.querySelectorAll("#browser-history-main option")).toHaveLength(0);

      await user.type(address, "http://localhost:4002/{Enter}");
      await waitFor(() => expect(screen.getByRole("tab", { name: "Private" })).toBeVisible());
      expect(screen.getByRole("combobox", { name: "Search or enter URL" })).toHaveFocus();

      // Deliberate focus move outside the browser while a new private tab is loading must be preserved.
      await user.click(screen.getByRole("button", { name: "New private tab" }));
      await user.type(screen.getByRole("combobox", { name: "Search or enter URL" }), "http://localhost:4003/{Enter}");
      await waitFor(() => expect(releaseOpen).not.toBeNull());
      const outside = screen.getByRole("button", { name: "Outside control" });
      outside.focus();
      expect(outside).toHaveFocus();
      releaseOpen!();
      await waitFor(() => expect(screen.getAllByRole("tab", { name: "Private" })).toHaveLength(2));
      expect(outside).toHaveFocus();
    } finally {
      useUi.setState({ recentUrls: priorRecent });
    }
  });
});
