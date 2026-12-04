import { act, render, screen, waitFor, within } from "@testing-library/react";
import { createElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { App } from "../../../app/App";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { SidebarNav } from "./SidebarChrome";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: false });
  window.location.hash = "";
});

const labels = () => within(document.querySelector(".sidebar-nav") as HTMLElement).getAllByRole("link").map((link) => link.textContent);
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
  it("explorer-crew: sits after Pull requests while the service says Crew Preview is on, with no list of crews or views under it", () => {
    useConnection.setState({ crewPreview: true });
    render(<SidebarNav route={{ name: "home" }} ledger={false} />);
    const names = labels();
    expect(names.indexOf("CrewPreview")).toBe(names.indexOf("Pull requests") + 1);
    // The crews and the Flow, Crew map and Taskboard entries under the row are Planned in the design.
    for (const planned of ["Flow", "Crew map", "Taskboard"]) expect(names).not.toContain(planned);
  });

  it("is not there while Crew Preview is off, and the shell asks no Crew route", () => {
    render(<SidebarNav route={{ name: "home" }} ledger={false} />);
    expect(labels()).not.toContain("CrewPreview");
    expect(crewCalls()).toHaveLength(0);
  });

  it("is known from the info the app reads at start: on in a Crew scenario, off otherwise, with no Crew request either way", async () => {
    mock.reset("crew");
    const on = render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Crew\s*Preview/ })).toBeVisible();
    expect(crewCalls().filter(([url]) => String(url).includes("/api/crew/preview"))).toHaveLength(0);
    on.unmount();
    useConnection.setState({ crewPreview: false });
    mock.reset("default");
    render(createElement(App));
    await screen.findByRole("link", { name: "Pull requests" });
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/info"))).toBe(true));
    expect(screen.queryByRole("link", { name: /^Crew/ })).toBeNull();
  });

  it("follows a service restarted with Crew Preview switched: the next focus reads the info again", async () => {
    mock.reset("crew");
    render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Crew\s*Preview/ })).toBeVisible();
    mock.reset("default");
    await focusWindow();
    await waitFor(() => expect(screen.queryByRole("link", { name: /^Crew\s*Preview/ })).toBeNull());
    expect(useConnection.getState().crewPreview).toBe(false);
    mock.reset("crew");
    await focusWindow();
    expect(await screen.findByRole("link", { name: /^Crew\s*Preview/ })).toBeVisible();
  });

  it("turns the Crew row off when the re-check on focus fails, and does not keep the old flag", async () => {
    mock.reset("crew");
    render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Crew\s*Preview/ })).toBeVisible();
    expect(useConnection.getState().crewPreview).toBe(true);
    // Other readers of the info (the quit check on focus, thread streams) draw from the same queue in no fixed order, so a short
    // queue can be spent before the re-check asks. Every read from now on fails, whoever asks first.
    mock.fail("/api/info", Number.MAX_SAFE_INTEGER);
    await focusWindow();
    await waitFor(() => expect(useConnection.getState().crewPreview).toBe(false));
    await waitFor(() => expect(screen.queryByRole("link", { name: /^Crew\s*Preview/ })).toBeNull());
  });

  it("fails closed: a start whose info cannot be read shows no Crew row, and the flag stays off", async () => {
    mock.reset("crew");
    mock.fail("/api/info", 20);
    render(createElement(App));
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/info"))).toBe(true));
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByRole("link", { name: /^Crew/ })).toBeNull();
    expect(useConnection.getState().crewPreview).toBe(false);
    expect(crewCalls()).toHaveLength(0);
  });
});
