import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { App } from "../../../app/App";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { SidebarNav, SlimSidebar } from "./SidebarChrome";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: false });
  window.location.hash = "";
});

const labels = () => within(document.querySelector(".sidebar-nav") as HTMLElement).queryAllByRole("link").map((link) => link.textContent);
/**
 * The window takes focus. The app listens for it from a passive effect that runs after the Crew row is on screen, so a focus sent the
 * moment the row shows can arrive before the listener exists and be lost. Letting React flush its effects first makes the event land.
 */
const focusWindow = async () => {
  await act(async () => {});
  await act(async () => {
    window.dispatchEvent(new Event("focus"));
  });
};
const crewCalls = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew"));

describe("the Crew row of the left bar", () => {
  it("puts Inbox and Crew at top level and collapses secondary tools into Tools & Apps", () => {
    useConnection.setState({ crewPreview: true });
    render(<SidebarNav route={{ name: "home" }} ledger={false} />);
    expect(labels().slice(0, 2)).toEqual([expect.stringMatching(/^Inbox/), "Crew"]);
    fireEvent.click(screen.getByRole("button", { name: "Tools & Apps" }));
    const names = labels();
    expect(names[0]).toMatch(/^Inbox/);
    expect(screen.getByRole("link", { name: /^Inbox/ }).getAttribute("href")).toMatch(/^#\/crew\/inbox/);
    expect(names.indexOf("Crew")).toBe(1);
    expect(names.indexOf("Reviews")).toBe(2);
    // The crews and the Flow, Crew map and Taskboard entries under the row are Planned in the design.
    for (const planned of ["Flow", "Crew map", "Taskboard"]) expect(names).not.toContain(planned);
  });

  it("is not there while Crew Preview is off, and the shell asks no Crew route", () => {
    render(<SidebarNav route={{ name: "home" }} ledger={false} />);
    expect(labels()).not.toContain("Crew");
    expect(crewCalls()).toHaveLength(0);
  });

  it("is known from the info the app reads at start: on in a Crew scenario, off otherwise, with no Crew request either way", async () => {
    mock.reset("crew");
    const on = render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
    expect(crewCalls().filter(([url]) => String(url).includes("/api/crew/preview"))).toHaveLength(0);
    on.unmount();
    useConnection.setState({ crewPreview: false });
    mock.reset("default");
    render(createElement(App));
    await screen.findByRole("button", { name: "Tools & Apps" });
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/info"))).toBe(true));
    expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull();
  });

  it("follows a service restarted with Crew Preview switched: the next focus reads the info again", async () => {
    mock.reset("crew");
    render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
    mock.reset("default");
    await focusWindow();
    await waitFor(() => expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull());
    expect(useConnection.getState().crewPreview).toBe(false);
    mock.reset("crew");
    await focusWindow();
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
  });

  it("turns the Crew row off when the re-check on focus fails, and does not keep the old flag", async () => {
    mock.reset("crew");
    render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
    expect(useConnection.getState().crewPreview).toBe(true);
    // Other readers of the info (the quit check on focus, thread streams) draw from the same queue in no fixed order, so a short
    // queue can be spent before the re-check asks. Every read from now on fails, whoever asks first.
    mock.fail("/api/info", Number.MAX_SAFE_INTEGER);
    await focusWindow();
    await waitFor(() => expect(useConnection.getState().crewPreview).toBe(false));
    await waitFor(() => expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull());
  });

  it("fails closed: a start whose info cannot be read shows no Crew row, and the flag stays off", async () => {
    mock.reset("crew");
    mock.fail("/api/info", 20);
    render(createElement(App));
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/info"))).toBe(true));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull();
    expect(useConnection.getState().crewPreview).toBe(false);
    expect(crewCalls()).toHaveLength(0);
  });

  it("keeps Crew nav, unread counts and badges out of the collapsed rail and matches the design rail metrics", async () => {
    mock.reset("crew-worker-stopped-twice");
    useConnection.setState({ crewPreview: true });
    render(<SlimSidebar route={{ name: "home" }} />);
    await act(async () => { await Promise.resolve(); });
    const rail = screen.getByRole("navigation", { name: "Chat shortcuts" });
    expect(within(rail).queryByRole("link", { name: /Inbox/ })).toBeNull();
    expect(rail.querySelector(".fv-nav-count")).toBeNull();
    expect(within(rail).getByRole("button", { name: "Search chats" })).toBeVisible();
    expect(within(rail).getByRole("link", { name: "New chat" })).toBeVisible();
    expect(within(rail).getByRole("link", { name: "Settings" })).toBeVisible();
    expect(crewCalls().filter(([url]) => String(url).includes("/api/crew/needs-you"))).toHaveLength(0);

    const css = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/sidebarRedesign.css"), "utf8");
    for (const pattern of [
      /\.sidebar-hd-ic\s*\{[^}]*width:\s*24px;[^}]*height:\s*24px;/s,
      /\.sidebar-proj-hd\s+\.sidebar-proj-ctrls\s+\.icon-btn\s*\{[^}]*width:\s*24px;[^}]*height:\s*24px;/s,
      /\.shell\[data-nav="hidden"\]:has\(> \.sidebar-slim\)\s*\{[^}]*grid-template-columns:\s*56px minmax\(0, 1fr\);/s,
      /\.sidebar-slim\s*\{[^}]*width:\s*56px;[^}]*gap:\s*6px;/s,
      /\.sidebar-slim\s+\.nav-row\s*\{[^}]*width:\s*40px;[^}]*height:\s*40px;[^}]*min-height:\s*40px;[^}]*border-radius:\s*10px;/s,
      /\.sidebar-slim\s+\.sidebar-rail-bots\s*\{[^}]*gap:\s*4px;/s,
      /\.sidebar-slim\s+\.sidebar-rail-face\s*\{[^}]*width:\s*40px;[^}]*height:\s*40px;[^}]*border-radius:\s*10px;/s,
    ]) expect(css).toMatch(pattern);
    expect(css).not.toMatch(/\.sidebar-slim\s+\.fv-nav-count/);
  });

  it("marks SlimSidebar Settings current on settings routes and keeps closed Work disclosure inert", () => {
    const { rerender } = render(<SlimSidebar route={{ name: "home" }} />);
    expect(screen.getByRole("link", { name: "Settings" })).not.toHaveAttribute("aria-current");

    rerender(<SlimSidebar route={{ name: "settings", section: null }} />);
    expect(screen.getByRole("link", { name: "Settings" })).toHaveAttribute("aria-current", "page");

    rerender(<SidebarNav route={{ name: "home" }} />);
    const tools = screen.getByRole("button", { name: "Tools & Apps" });
    const panel = document.getElementById(tools.getAttribute("aria-controls")!)!;
    expect(tools).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("data-open", "false");
    expect(panel).toHaveAttribute("aria-hidden", "true");
    expect(panel).toHaveAttribute("inert");
    expect(panel.querySelector(".sidebar-ws-list")).not.toBeNull();
  });
});
