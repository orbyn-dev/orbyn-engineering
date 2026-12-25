import { render, screen, within, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { SettingsPage } from "./SettingsPage";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

const crumbs = () => screen.getByRole("navigation", { name: "Breadcrumb" });

describe("the Settings breadcrumb (K55)", () => {
  it("omits the breadcrumb on a top-level page and keeps the section navigation landmark", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    expect(await screen.findByRole("heading", { level: 1 })).toHaveTextContent("General");
    expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
    expect(screen.getByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
  });

  it("is a reachable link by keyboard on a sub-page and goes to the first page", async () => {
    const user = userEvent.setup();
    render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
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
    expect(within(nav).getByRole("link", { name: "General" })).toHaveAttribute("href", "#/settings/general");
    expect(within(nav).getByText("Theme editor")).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: /^Back to/ })).toBeNull();
  });

  it("leaves a sub-page through the breadcrumb link back to General", async () => {
    const user = userEvent.setup();
    render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
    await user.click(within(crumbs()).getByRole("link", { name: "General" }));
    expect(window.location.hash).toBe("#/settings/general");
  });

  it("swaps the breadcrumb for a back link on a sub-page at <= 767 px, and keeps the full breadcrumb at >= 768 px", async () => {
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
      for (const width of [375, 599, 640, 767]) {
        observeWidth(width);
        const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
        const back = await screen.findByRole("link", { name: "Back to General" });
        expect(back).toHaveAttribute("href", "#/settings/general");
        expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
        unmount();
      }
      for (const width of [768, 900]) {
        observeWidth(width);
        const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
        const nav = await screen.findByRole("navigation", { name: "Breadcrumb" });
        expect(within(nav).getByRole("link", { name: "Settings" })).toHaveAttribute("href", "#/settings/general");
        expect(within(nav).getByRole("link", { name: "General" })).toHaveAttribute("href", "#/settings/general");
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
  it("opens General with a note that names the page, and the heading names General", async () => {
    render(<SettingsPage section={null} unknown="voice" onClose={() => undefined} />);
    const note = await screen.findByRole("status");
    expect(note).toHaveTextContent("There is no setting called “voice” in this app. Showing General instead.");
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("General");
    expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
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
    await screen.findByRole("heading", { level: 1 });
    expect(screen.queryByText(/There is no setting called/)).toBeNull();
  });
});

describe("consolidated Crew & System pages render directly without legacy gate notes", () => {
  it("opens Crew & Bots directly and maps legacy account links to System & Shortcuts", async () => {
    const { unmount } = render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "Crew & Bots" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByText(/off on this device/)).toBeNull();
    unmount();

    render(<SettingsPage section="account" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "System & Shortcuts" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByText(/off on this device/)).toBeNull();
  });

  it("shows no note for a page that is on", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    await screen.findByRole("heading", { level: 1 });
    expect(screen.queryByText(/off on this device/)).toBeNull();
  });
});

it("keeps the explicit machine and checkout in both theme editor ancestor links", async () => {
  const scope = "?machine=away&project=mock%3Ap-app&checkout=p-app";
  window.location.hash = "#/settings/appearance/theme-editor" + scope;
  render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
  await waitFor(() => expect(within(crumbs()).getByRole("link", { name: "General" })).toHaveAttribute("href", "#/settings/general" + scope));
  expect(within(crumbs()).getByRole("link", { name: "Settings" })).toHaveAttribute("href", "#/settings/general" + scope);
});
