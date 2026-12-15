import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { StartView } from "./StartView";

function serve(servers: unknown[]) {
  vi.stubGlobal("fetch", async (path: string) => {
    const body = path.endsWith("/servers") ? servers : [];
    return new Response(JSON.stringify(body), { status: 200 });
  });
}
const view = () => render(<StartView threadId="t" onOpen={() => undefined} profile="" setProfile={() => undefined} isPrivate={false} />);

afterEach(() => vi.restoreAllMocks());

describe("the Browser start view's server list wording (R13)", () => {
  it("says servers running when the tab opened are listed, and never says automatically", async () => {
    serve([]);
    view();
    expect(await screen.findByText(/Browser-ready localhost servers running when you open this tab are listed here\./)).toBeInTheDocument();
    expect(screen.queryByText(/automatically/i)).not.toBeInTheDocument();
    expect(screen.queryByText("Listed when this tab opened. Open a new tab to look again.")).not.toBeInTheDocument();
  });

  it("with servers listed, drops the empty sentence and adds the one line under the list", async () => {
    serve([{ port: 5173, pid: 1, process: "vite", in_checkout: false }]);
    view();
    expect(await screen.findByText("Listed when this tab opened. Open a new tab to look again.")).toBeInTheDocument();
    expect(screen.getByRole("list", { name: "Local servers" })).toBeInTheDocument();
    expect(screen.queryByText(/running when you open this tab are listed here/)).not.toBeInTheDocument();
    expect(screen.queryByText(/automatically/i)).not.toBeInTheDocument();
  });
});

type Call = { method: string; path: string };

/** Serves profiles and servers, records every request, and answers a stop with `stop`. */
function serveAll(options: { profiles?: unknown[]; servers?: unknown[]; stop?: Response } = {}) {
  const calls: Call[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    calls.push({ method: init?.method ?? "GET", path });
    if (path.includes("/stop")) return options.stop ?? new Response(null, { status: 204 });
    if (path.includes("/browser-profiles")) return new Response(JSON.stringify(options.profiles ?? []), { status: 200 });
    return new Response(JSON.stringify(options.servers ?? []), { status: 200 });
  });
  return calls;
}

function open(props: { profile?: string; isPrivate?: boolean } = {}) {
  const onOpen = vi.fn<(url: string) => void>();
  const setProfile = vi.fn<(id: string) => void>();
  render(<StartView threadId="t" onOpen={onOpen} profile={props.profile ?? ""} setProfile={setProfile} isPrivate={props.isPrivate ?? false} />);
  return { onOpen, setProfile };
}

beforeEach(() => {
  useUi.setState({ toasts: [], recentUrls: [] });
});

describe("the Browser start view's profiles, servers and recent pages", () => {
  it("says a private tab keeps its pages out of history, and says nothing otherwise", async () => {
    serveAll();
    useUi.setState({ recentUrls: ["https://example.com/last-page"] });
    open({ isPrivate: true });
    expect(screen.queryByRole("list", { name: "Recent pages" })).toBeNull();
    expect(await screen.findByText("This tab is private: its pages stay out of your history.")).toBeInTheDocument();
  });

  it("shows no private note and no profile picker for an ordinary tab with no profiles", async () => {
    const calls = serveAll();
    open();
    await waitFor(() => expect(calls.some((call) => call.path.includes("/browser-profiles"))).toBe(true));
    await screen.findByText(/Browser-ready localhost servers/);
    expect(screen.queryByText(/This tab is private/)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Profile" })).not.toBeInTheDocument();
  });

  it("offers the saved profiles, disables one in use, and reports the one chosen", async () => {
    serveAll({ profiles: [{ id: "w", name: "Work", in_use: false }, { id: "h", name: "Home", in_use: true }] });
    const { setProfile } = open({ profile: "" });
    const select = await screen.findByRole("button", { name: "Profile" });
    await userEvent.click(select);
    expect(screen.getByRole("option", { name: "None, ends with the tab" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Home" })).toBeDisabled();
    expect(screen.getByRole("option", { name: "Work" })).toBeEnabled();
    await userEvent.click(screen.getByRole("option", { name: "Work" }));
    expect(setProfile).toHaveBeenCalledWith("w");
  });

  it("opens a listed server at its localhost address", async () => {
    serveAll({ servers: [{ port: 5173, pid: 11, process: "vite", in_checkout: false }] });
    const { onOpen } = open();
    await userEvent.click(await screen.findByRole("button", { name: /localhost:5173/ }));
    expect(onOpen).toHaveBeenCalledWith("http://localhost:5173");
    expect(screen.getByText("vite")).toBeInTheDocument();
  });

  it("offers Stop only for a server that runs in this checkout", async () => {
    serveAll({
      servers: [
        { port: 5173, pid: 11, process: "vite", in_checkout: true },
        { port: 8080, pid: 12, process: "other", in_checkout: false },
      ],
    });
    open();
    await screen.findByRole("list", { name: "Local servers" });
    expect(screen.getByRole("button", { name: "Stop localhost:5173" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Stop localhost:8080" })).not.toBeInTheDocument();
  });

  it("stops a server and reads the list again", async () => {
    const calls = serveAll({ servers: [{ port: 5173, pid: 11, process: "vite", in_checkout: true }] });
    open();
    await userEvent.click(await screen.findByRole("button", { name: "Stop localhost:5173" }));
    await waitFor(() => expect(calls.filter((call) => call.method === "GET" && call.path.endsWith("/servers"))).toHaveLength(2));
    expect(calls.find((call) => call.method === "POST")?.path).toMatch(/\/servers\/11\/stop$/);
    expect(useUi.getState().toasts).toEqual([]);
  });

  it("says so when the server could not be stopped", async () => {
    serveAll({
      servers: [{ port: 5173, pid: 11, process: "vite", in_checkout: true }],
      stop: new Response(JSON.stringify({ error: { code: "gone", message: "No such process." } }), { status: 500 }),
    });
    open();
    await userEvent.click(await screen.findByRole("button", { name: "Stop localhost:5173" }));
    await waitFor(() => expect(useUi.getState().toasts).toHaveLength(1));
    expect(useUi.getState().toasts[0]?.text).toMatch(/^Couldn't stop it\. /);
  });

  it("lists recent pages and opens the one chosen", async () => {
    serveAll();
    useUi.setState({ recentUrls: ["http://localhost:3000/a", "https://example.com"] });
    const { onOpen } = open();
    const list = await screen.findByRole("list", { name: "Recent pages" });
    expect(list.querySelectorAll("li")).toHaveLength(2);
    await userEvent.click(screen.getByRole("button", { name: "https://example.com" }));
    expect(onOpen).toHaveBeenCalledWith("https://example.com");
  });

  it("draws no recent list when there are none", async () => {
    serveAll();
    open();
    await screen.findByText(/Browser-ready localhost servers/);
    expect(screen.queryByRole("list", { name: "Recent pages" })).not.toBeInTheDocument();
  });
});

describe("the Browser panel with no page open", () => {
  it("x-browser-empty: with no page open and nothing listed, the heading and the two-sentence line are all it draws", async () => {
    serveAll();
    const { container } = render(<StartView threadId="t-empty" onOpen={() => undefined} profile="" setProfile={() => undefined} isPrivate={false} />);
    expect(await screen.findByRole("heading", { name: "No preview yet" })).toBeVisible();
    expect(
      screen.getByText("Type a URL above, or run a dev script. Browser-ready localhost servers running when you open this tab are listed here."),
    ).toBeVisible();
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Profile" })).not.toBeInTheDocument();
    expect(container.querySelector(".browser-start")?.children).toHaveLength(2);
  });
});
