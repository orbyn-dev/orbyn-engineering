import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { setViewportWidth } from "../../../test-support";
import { BrowserPanel } from "./BrowserPanel";
import { useBrowserPanels } from "./browserPanels";

class FakeSocket {
  static all: FakeSocket[] = [];
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(readonly url = "") {
    FakeSocket.all.push(this);
  }
  close() {}
}

const tab = (control: PreviewTab["control"], over: Partial<PreviewTab> = {}): PreviewTab => ({
  id: "first", thread_id: "t", url: "https://example.com/", title: "first", control, recording: false, viewers: 0, width: 1280, height: 800,
  can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system", mobile: false, private: false, profile: null, opened_by: "person", crashed: false, load: "idle",
  ...over,
});

beforeEach(() => {
  useBrowserPanels.setState({ moved: {} });
  FakeSocket.all = [];
  vi.stubGlobal("WebSocket", FakeSocket);
});
afterEach(() => {
  vi.unstubAllGlobals();
  FakeSocket.all = [];
});

function serve(control: PreviewTab["control"], answer: (resolve: (response: Response) => void) => void, over: Partial<PreviewTab> = {}) {
  const posts: unknown[] = [];
  vi.stubGlobal("fetch", (path: string, init?: RequestInit) => {
    if (path.endsWith("/control")) {
      posts.push(JSON.parse(String(init?.body)));
      return new Promise<Response>(answer);
    }
    const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? [tab(control, over)] : {};
    return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }));
  });
  return posts;
}

function serveStateful(initial: PreviewTab) {
  let current = initial;
  const posts: { human: boolean }[] = [];
  vi.stubGlobal("fetch", (path: string, init?: RequestInit) => {
    if (path.endsWith("/control")) {
      const body = JSON.parse(String(init?.body)) as { human: boolean };
      posts.push(body);
      if (body.human) {
        current = {
          ...current,
          control: "human",
          agent_control: current.agent_control ? "paused" : undefined,
        };
      } else {
        current = {
          ...current,
          control: "none",
          agent_control: current.agent_control === "paused" ? "handed_back" : current.agent_control,
        };
      }
      return Promise.resolve(new Response(JSON.stringify(current), { status: 200 }));
    }
    const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? [current] : {};
    return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }));
  });
  return {
    posts,
    setAgentControl: (agent_control: PreviewTab["agent_control"]) => {
      current = { ...current, agent_control };
    },
  };
}

it("shows a red line when taking control is refused, leaves the button unpressed and sends one request for a double press", async () => {
  const user = userEvent.setup();
  let refuse: () => void = () => undefined;
  const posts = serve("none", (resolve) => { refuse = () => resolve(new Response(JSON.stringify({ code: "unavailable", message: "The service did not answer." }), { status: 503 })); });
  render(<BrowserPanel threadId="t" />);
  const hand = await screen.findByRole("button", { name: "Take control" });
  await user.dblClick(hand);
  refuse();
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t take control. The service did not answer.");
  expect(posts).toEqual([{ human: true }]);
  expect(screen.getByRole("button", { name: "Take control" })).toHaveAttribute("aria-pressed", "false");
});

it("says Give control back, pressed, while the person holds the page, and sends the hand-back once", async () => {
  const user = userEvent.setup();
  let release: () => void = () => undefined;
  const posts = serve("human", (resolve) => { release = () => resolve(new Response("{}", { status: 200 })); });
  render(<BrowserPanel threadId="t" />);
  const hand = await screen.findByRole("button", { name: "Give control back" });
  expect(hand).toHaveAttribute("aria-pressed", "true");
  await user.dblClick(hand);
  release();
  await waitFor(() => expect(posts.length).toBeGreaterThan(0));
  expect(posts).toEqual([{ human: false }]);
});

it("shows a red line when giving control back is refused, and the button stays pressed", async () => {
  const user = userEvent.setup();
  let refuse: () => void = () => undefined;
  const posts = serve("human", (resolve) => { refuse = () => resolve(new Response(JSON.stringify({ code: "unavailable", message: "The service did not answer." }), { status: 503 })); });
  render(<BrowserPanel threadId="t" />);
  await user.click(await screen.findByRole("button", { name: "Give control back" }));
  refuse();
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t give control back. The service did not answer.");
  expect(posts).toEqual([{ human: false }]);
  expect(screen.getByRole("button", { name: "Give control back" })).toHaveAttribute("aria-pressed", "true");
});

it("pb-h16-agent-active and pb-h16-handed-back: transitions through agent-active -> Take over -> Hand back -> handed-back", async () => {
  const user = userEvent.setup();
  const state = serveStateful(tab("none", { opened_by: "agent", agent_control: "active" }));
  render(<BrowserPanel threadId="t" />);

  // Agent-active banner and blue focus ring on the frame.
  const banner = await screen.findByRole("status");
  expect(banner).toHaveAttribute("aria-live", "polite");
  expect(banner).toHaveAttribute("data-agent-state", "agent-active");
  expect(banner).toHaveTextContent("Agent is using Preview");
  const takeOver = screen.getByRole("button", { name: "Take over" });

  await waitFor(() => expect(FakeSocket.all.some((s) => !s.url.includes("/pointer") && s.onmessage)).toBe(true));
  act(() => FakeSocket.all.find((s) => !s.url.includes("/pointer"))?.onmessage?.({ data: "AAAA" }));
  const frame = await screen.findByRole("img", { name: /^Page at/ });
  expect(frame).toHaveAttribute("data-agent-active", "true");
  expect(frame).not.toHaveAttribute("data-human");

  // Take over pauses agent control and gives control to the user without reloading.
  await user.click(takeOver);
  expect(state.posts).toEqual([{ human: true }]);
  expect(await screen.findByText("You have control")).toBeVisible();
  expect(screen.getByRole("status")).toHaveAttribute("data-agent-state", "paused");
  expect(screen.getByRole("button", { name: "Give control back" })).toHaveAttribute("aria-pressed", "true");
  expect(frame).toHaveAttribute("data-human", "true");
  expect(frame).not.toHaveAttribute("data-agent-active");

  // Hand back returns control and shows the handed-back confirmation state.
  await user.click(screen.getByRole("button", { name: "Hand back" }));
  expect(state.posts).toEqual([{ human: true }, { human: false }]);
  expect(await screen.findByText("Handed back. Agent is continuing.")).toBeVisible();
  const handedBanner = screen.getByRole("status");
  expect(handedBanner).toHaveAttribute("aria-live", "polite");
  expect(handedBanner).toHaveAttribute("data-agent-state", "handed-back");
  expect(screen.queryByRole("button", { name: "Take over" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Hand back" })).toBeNull();
  expect(frame).not.toHaveAttribute("data-human");

  // Returning to active agent driving restores the agent-active banner.
  state.setAgentControl("active");
  await user.click(screen.getByRole("button", { name: "Reload" }));
  expect(await screen.findByText("Agent is using Preview")).toBeVisible();
  expect(screen.getByRole("button", { name: "Take over" })).toBeVisible();
  expect(frame).toHaveAttribute("data-agent-active", "true");
});

it("guards double-clicks with busy state during Take over and Hand back", async () => {
  const user = userEvent.setup();
  let resolveRequest: ((response: Response) => void) | null = null;
  let current = tab("none", { opened_by: "agent", agent_control: "active" });
  const posts: { human: boolean }[] = [];
  vi.stubGlobal("fetch", (path: string, init?: RequestInit) => {
    if (path.endsWith("/control")) {
      const body = JSON.parse(String(init?.body)) as { human: boolean };
      posts.push(body);
      return new Promise<Response>((resolve) => {
        resolveRequest = resolve;
      });
    }
    const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? [current] : {};
    return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }));
  });

  render(<BrowserPanel threadId="t" />);
  const takeOver = await screen.findByRole("button", { name: "Take over" });
  await user.dblClick(takeOver);
  expect(posts).toEqual([{ human: true }]);
  expect(takeOver).toBeDisabled();
  expect(takeOver).toHaveAttribute("aria-busy", "true");
  expect(screen.getByRole("button", { name: "Take control" })).toBeDisabled();

  current = { ...current, control: "human", agent_control: "paused" };
  act(() => resolveRequest?.(new Response(JSON.stringify(current), { status: 200 })));

  const handBack = await screen.findByRole("button", { name: "Hand back" });
  expect(handBack).toBeEnabled();
  await user.dblClick(handBack);
  expect(posts).toEqual([{ human: true }, { human: false }]);
  expect(handBack).toBeDisabled();
  expect(handBack).toHaveAttribute("aria-busy", "true");
  expect(screen.getByRole("button", { name: "Give control back" })).toBeDisabled();

  current = { ...current, control: "none", agent_control: "handed_back" };
  act(() => resolveRequest?.(new Response(JSON.stringify(current), { status: 200 })));
  expect(await screen.findByText("Handed back. Agent is continuing.")).toBeVisible();
});

it("shows an alert and preserves state when Take over or Hand back is refused", async () => {
  const user = userEvent.setup();
  let refuse: () => void = () => undefined;
  const posts = serve("none", (resolve) => {
    refuse = () => resolve(new Response(JSON.stringify({ code: "unavailable", message: "The service did not answer." }), { status: 503 }));
  }, { opened_by: "agent", agent_control: "active" });

  render(<BrowserPanel threadId="t" />);
  await user.click(await screen.findByRole("button", { name: "Take over" }));
  refuse();
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t take control. The service did not answer.");
  expect(posts).toEqual([{ human: true }]);
  expect(screen.getByText("Agent is using Preview")).toBeVisible();
  expect(screen.getByRole("button", { name: "Take over" })).toBeEnabled();

  const postsBack = serve("human", (resolve) => {
    refuse = () => resolve(new Response(JSON.stringify({ code: "unavailable", message: "The service did not answer." }), { status: 503 }));
  }, { opened_by: "agent", agent_control: "paused" });
  render(<BrowserPanel threadId="t-2" />);
  await user.click(await screen.findByRole("button", { name: "Hand back" }));
  refuse();
  await waitFor(() =>
    expect(screen.getAllByRole("alert").at(-1)).toHaveTextContent("Couldn’t give control back. The service did not answer."),
  );
  expect(postsBack).toEqual([{ human: false }]);
  expect(screen.getByText("You have control")).toBeVisible();
  expect(screen.getByRole("button", { name: "Hand back" })).toBeEnabled();
});

it("keeps keyboard focus on the banner action button across Take over -> Hand back", async () => {
  const user = userEvent.setup();
  serveStateful(tab("none", { opened_by: "agent", agent_control: "active" }));
  render(<BrowserPanel threadId="t" />);

  const takeOver = await screen.findByRole("button", { name: "Take over" });
  takeOver.focus();
  expect(takeOver).toHaveFocus();
  await user.keyboard("{Enter}");

  const handBack = await screen.findByRole("button", { name: "Hand back" });
  expect(handBack).toHaveFocus();
  await user.keyboard(" ");

  expect(await screen.findByText("Handed back. Agent is continuing.")).toBeVisible();
});

it("pb-h16-agent-active-narrow: keeps banner text and button on a single line in a 320 px viewport", async () => {
  const priorWidth = window.innerWidth;
  setViewportWidth(320);
  try {
    serveStateful(tab("none", { opened_by: "agent", agent_control: "active" }));
    const user = userEvent.setup();
    render(<BrowserPanel threadId="t" />);

    expect(await screen.findByText("Agent is using Preview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Take over" }));
    expect(await screen.findByText("You have control")).toBeVisible();
    expect(screen.getByRole("button", { name: "Hand back" })).toBeVisible();

    const browserCss = readFileSync(join(process.cwd(), "src/styles/browser.css"), "utf8");
    expect(browserCss).toMatch(/\.browser-agent-banner\s*\{[^}]*display:\s*flex;[^}]*align-items:\s*center;/s);
    expect(browserCss).toMatch(/\.browser-agent-banner-text\s*\{[^}]*min-width:\s*0;[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;[^}]*white-space:\s*nowrap;/s);
    expect(browserCss).toMatch(/\.browser-agent-banner \.btn\s*\{[^}]*flex:\s*none;/s);
    expect(browserCss).toMatch(/\.browser-frame\[data-agent-active\]\s*\{[^}]*outline:\s*2px solid var\(--color-blueSolid\);/s);
  } finally {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
  }
});

it("pb-h16-human-hold: shows no agent banner when a person holds an idle tab without an agent", async () => {
  serve("human", () => undefined);
  const { container } = render(<BrowserPanel threadId="t" />);
  await screen.findByRole("button", { name: "Give control back" });
  expect(container.querySelector(".browser-agent-banner")).toBeNull();
});
