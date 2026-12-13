import { act, render, screen, within, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountView } from "../../generated/AccountView";
import { writeKept } from "../../lib/keptData";
import { useConnection } from "../../product/state/connection";
import { installMockFetch } from "../../test-support";
import { holdFetch } from "../../wire.test-support";
import { SettingsPage } from "./SettingsPage";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

const crumbs = () => screen.getByRole("navigation", { name: "Breadcrumb" });

describe("the Settings breadcrumb (K55)", () => {
  it("names the open page under Settings, the current page marked and not a link", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Breadcrumb" });
    const settings = within(nav).getByRole("link", { name: "Settings" });
    expect(settings).toHaveAttribute("href", "#/settings/general");
    const here = within(nav).getByText("Chat");
    expect(here).toHaveAttribute("aria-current", "page");
    expect(within(nav).queryByRole("link", { name: "Chat" })).toBeNull();
    // The section list keeps its own landmark and its own current page.
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
    expect(screen.getByRole("link", { name: "Chat" })).toHaveAttribute("aria-current", "page");
  });

  it("is a reachable link by keyboard and goes to the first page", async () => {
    const user = userEvent.setup();
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    const link = within(await screen.findByRole("navigation", { name: "Breadcrumb" })).getByRole("link", { name: "Settings" });
    link.focus();
    expect(link).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(window.location.hash).toBe("#/settings/general");
  });

  it("shows the whole path on a sub-page, each ancestor a link back, and no back link on a wide window", async () => {
    render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Breadcrumb" });
    expect(within(nav).getByRole("link", { name: "Settings" })).toBeVisible();
    expect(within(nav).getByRole("link", { name: "Appearance" })).toHaveAttribute("href", "#/settings/appearance");
    expect(within(nav).getByText("Theme editor")).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: /^Back to/ })).toBeNull();
    // The editor itself draws its controls without its own back link.
    expect(await screen.findByRole("button", { name: "Import…" })).toBeVisible();
  });

  it("opens the Theme editor from the Appearance row and leaves it through the breadcrumb", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<SettingsPage section="appearance" onClose={() => undefined} />);
    expect(within(await screen.findByRole("navigation", { name: "Breadcrumb" })).getByText("Appearance")).toHaveAttribute("aria-current", "page");
    await user.click(await screen.findByRole("button", { name: "Edit…" }));
    expect(window.location.hash).toBe("#/settings/appearance/theme-editor");
    rerender(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
    await user.click(within(crumbs()).getByRole("link", { name: "Appearance" }));
    expect(window.location.hash).toBe("#/settings/appearance");
    rerender(<SettingsPage section="appearance" onClose={() => undefined} />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Edit…" })).toHaveFocus());
  });

  it("swaps the breadcrumb for a back link on a sub-page at <= 640 px, and keeps the full breadcrumb at >= 641 px", async () => {
    const original = globalThis.ResizeObserver;
    const observeWidth = (width: number) => {
      class Measured {
        constructor(private readonly cb: ResizeObserverCallback) {}
        observe() { this.cb([{ contentRect: { width } } as ResizeObserverEntry], this as unknown as ResizeObserver); }
        disconnect() {}
        unobserve() {}
      }
      vi.stubGlobal("ResizeObserver", Measured);
    };
    try {
      for (const width of [375, 599, 640]) {
        observeWidth(width);
        const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
        const back = await screen.findByRole("link", { name: "Back to Appearance" });
        expect(back).toHaveAttribute("href", "#/settings/appearance");
        expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
        unmount();
      }
      for (const width of [641, 768]) {
        observeWidth(width);
        const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
        const nav = await screen.findByRole("navigation", { name: "Breadcrumb" });
        expect(within(nav).getByRole("link", { name: "Settings" })).toHaveAttribute("href", "#/settings/general");
        expect(within(nav).getByRole("link", { name: "Appearance" })).toHaveAttribute("href", "#/settings/appearance");
        expect(within(nav).getByText("Theme editor")).toHaveAttribute("aria-current", "page");
        expect(screen.queryByRole("link", { name: /^Back to/ })).toBeNull();
        unmount();
      }
    } finally {
      vi.stubGlobal("ResizeObserver", original);
    }
  });
});

describe("an address Settings does not have (K55)", () => {
  it("opens General with a note that names the page, and the breadcrumb names General", async () => {
    render(<SettingsPage section={null} unknown="voice" onClose={() => undefined} />);
    const note = await screen.findByRole("status");
    expect(note).toHaveTextContent("There is no setting called “voice” in this app. Showing General instead.");
    expect(within(crumbs()).getByText("General")).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
  });

  it("is not left empty, and Dismiss only closes the note", async () => {
    const user = userEvent.setup();
    render(<SettingsPage section={null} unknown="voice" onClose={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/There is no setting called/)).toBeNull();
    expect(screen.getByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
  });

  it("draws a hostile or long page name as plain, shortened text", async () => {
    render(<SettingsPage section={null} unknown={`<img src=x onerror=alert(1)>${"a".repeat(80)}`} onClose={() => undefined} />);
    const note = await screen.findByRole("status");
    expect(note.querySelector("img")).toBeNull();
    expect(note.textContent).toContain("<img src=x");
    expect(note.textContent!.length).toBeLessThan(140);
  });

  it("shows no note for the bare Settings address", async () => {
    render(<SettingsPage section={null} onClose={() => undefined} />);
    await screen.findByRole("navigation", { name: "Breadcrumb" });
    expect(screen.queryByText(/There is no setting called/)).toBeNull();
  });
});

describe("an address naming a page that is off on this device (pb-k55-gated)", () => {
  it("opens General with a note that says the page is off, not that it does not exist", async () => {
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    const note = await screen.findByRole("status");
    expect(note).toHaveTextContent("That page is off on this device: “Crew”. Showing General instead.");
    expect(screen.queryByText(/There is no setting called/)).toBeNull();
    expect(within(crumbs()).getByText("General")).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Crew" })).toBeNull();
  });

  it("says the same for Account while sign-in is off, and Dismiss only closes the note", async () => {
    const user = userEvent.setup();
    installMockFetch();
    // The note waits for this mount own read, so the read has to answer before it may draw.
    const account = holdFetch("GET", "/api/account");
    render(<SettingsPage section="account" onClose={() => undefined} />);
    await waitFor(() => expect(account.signals.length).toBeGreaterThan(0));
    await act(async () => {
      account.release();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(await screen.findByRole("status")).toHaveTextContent("That page is off on this device: “Account”.");
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/That page is off/)).toBeNull();
    expect(screen.getByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
  });

  it("shows no note for a page that is on", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    await screen.findByRole("navigation", { name: "Breadcrumb" });
    expect(screen.queryByText(/off on this device/)).toBeNull();
  });

  it("holds the Crew note until the connection info answers, then shows it", async () => {
    installMockFetch();
    // The app's start-time read has not answered: the Crew flag is still its false start value.
    useConnection.setState({ remote: false, crewPreview: false });
    const info = holdFetch("GET", "/api/info");
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
    await waitFor(() => expect(info.signals.length).toBeGreaterThan(0));
    // Nothing says the page is off while the connection info is in flight.
    expect(screen.queryByText(/off on this device/)).toBeNull();
    expect(screen.queryByText(/There is no setting called/)).toBeNull();
    await act(async () => {
      info.release();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    // It answered Crew is off: the note says so, once.
    expect(await screen.findByText(/off on this device/)).toHaveTextContent("That page is off on this device: “Crew”.");
  });

  it("holds the Account note until the account read answers", async () => {
    installMockFetch();
    const account = holdFetch("GET", "/api/account");
    render(<SettingsPage section="account" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
    await waitFor(() => expect(account.signals.length).toBeGreaterThan(0));
    // Nothing says the page is off while the account read is in flight: its gate may be on.
    expect(screen.queryByText(/off on this device/)).toBeNull();
    expect(screen.queryByText(/There is no setting called/)).toBeNull();
    // The read was only held for that check; letting it answer leaves no read in flight for the next test.
    await act(async () => {
      account.release();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  });

  it("shows the Account note once the account read answers the gate is off", async () => {
    installMockFetch();
    // The default mock has the sign-in gate off: the read answers `available: false` and only then may the note draw.
    const account = holdFetch("GET", "/api/account");
    render(<SettingsPage section="account" onClose={() => undefined} />);
    await waitFor(() => expect(account.signals.length).toBeGreaterThan(0));
    expect(screen.queryByText(/off on this device/)).toBeNull();
    await act(async () => {
      account.release();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(await screen.findByText(/off on this device/)).toHaveTextContent("That page is off on this device: “Account”.");
  });

  it("does not draw the Account note from a kept answer a previous mount left", async () => {
    const mock = installMockFetch();
    // A previous visit's read answered and `useAsync` kept it for a revisit: a mount starts `ready` with this answer and
    // only then reads again. What it keeps says the gate is off, so nothing here may be called off before its own read.
    writeKept("account", mock.handle("GET", "/api/account").body as AccountView);
    const account = holdFetch("GET", "/api/account");
    render(<SettingsPage section="account" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
    await waitFor(() => expect(account.signals.length).toBeGreaterThan(0));
    expect(screen.queryByText(/off on this device/)).toBeNull();
    expect(screen.queryByText(/There is no setting called/)).toBeNull();
    // Its own read answers the same fact: only now may the note say the page is off.
    await act(async () => {
      account.release();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(await screen.findByText(/off on this device/)).toHaveTextContent("That page is off on this device: “Account”.");
  });

  it("keeps the Account note hidden when its own read fails, even with a kept answer", async () => {
    const mock = installMockFetch();
    writeKept("account", mock.handle("GET", "/api/account").body as AccountView);
    mock.fail("/api/account", 1, 503, "account_offline");
    render(<SettingsPage section="account" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
    const reads = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url) === "/api/account").length;
    await waitFor(() => expect(reads()).toBeGreaterThan(0));
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
    // Unknown is not off: a failed read draws no note, and an answer kept before this mount may not stand in for it.
    expect(screen.queryByText(/off on this device/)).toBeNull();
  });

  it("never calls a Crew page off when the connection info says Crew is on, even before the flag catches up", async () => {
    const mock = installMockFetch();
    mock.reset("crew");
    // What the app's flag holds until its start-time read answers, while the service is in fact running Crew Preview.
    useConnection.setState({ remote: false, crewPreview: false });
    const info = holdFetch("GET", "/api/info");
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
    await waitFor(() => expect(info.signals.length).toBeGreaterThan(0));
    expect(screen.queryByText(/off on this device/)).toBeNull();
    await act(async () => {
      info.release();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    // The answer says Crew is on: no note, in or after the loading state. Only the flag (the app's own read) draws the page.
    expect(screen.queryByText(/off on this device/)).toBeNull();
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
    expect(screen.queryByText(/off on this device/)).toBeNull();
  });
});

it("keeps the explicit machine and checkout in both theme editor ancestor links", async () => {
  const scope = "?machine=away&project=mock%3Ap-app&checkout=p-app";
  window.location.hash = "#/settings/appearance/theme-editor" + scope;
  render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
  await waitFor(() => expect(within(crumbs()).getByRole("link", { name: "Appearance" })).toHaveAttribute("href", "#/settings/appearance" + scope));
  expect(within(crumbs()).getByRole("link", { name: "Settings" })).toHaveAttribute("href", "#/settings/general" + scope);
});
