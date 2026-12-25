import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { installMockFetch } from "../../test-support";
import { SettingsPage } from "./SettingsPage";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

describe("the Settings section navigation landmark", () => {
  it("omits the breadcrumb on a top-level page and keeps the section navigation landmark", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    expect(await screen.findByRole("heading", { level: 1 })).toHaveTextContent("General");
    expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
    expect(screen.getByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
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
  it("opens Crew & Bots directly and maps legacy account links to System", async () => {
    const { unmount } = render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "Crew & Bots" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByText(/off on this device/)).toBeNull();
    unmount();

    render(<SettingsPage section="account" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "System" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByText(/off on this device/)).toBeNull();
  });

  it("shows no note for a page that is on", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    await screen.findByRole("heading", { level: 1 });
    expect(screen.queryByText(/off on this device/)).toBeNull();
  });
});
