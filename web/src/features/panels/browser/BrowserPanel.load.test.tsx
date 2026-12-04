import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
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
});
