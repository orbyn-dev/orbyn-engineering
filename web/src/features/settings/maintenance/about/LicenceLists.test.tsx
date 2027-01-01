import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../../test-support";
import { MaintenanceSection } from "../Maintenance";
import { LicenceLists } from "./AboutParts";

const originalScrollIntoView = Object.getOwnPropertyDescriptor(Element.prototype, "scrollIntoView");

beforeEach(() => {
  installMockFetch();
});

afterEach(() => {
  vi.restoreAllMocks();
  if (originalScrollIntoView) Object.defineProperty(Element.prototype, "scrollIntoView", originalScrollIntoView);
  else delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
});

describe("UX-749: Open-source licences focus management", () => {
  it("completes a full keyboard round-trip from View through LicenceLists and back without resetting Tab order", async () => {
    const user = userEvent.setup();
    render(<MaintenanceSection />);

    const view = await screen.findByRole("button", { name: "View" });
    view.focus();
    await user.keyboard("{Enter}");

    const back = screen.getByRole("button", { name: "System" });
    expect(back).toHaveFocus();

    await user.tab();
    expect(screen.getByRole("radio", { name: /App/ })).toHaveFocus();

    await user.click(screen.getByRole("radio", { name: /Service/ }));
    const find = screen.getByRole("textbox", { name: "Find a package" });
    await user.type(find, "no-such-crate");
    expect(screen.getByRole("status")).toHaveTextContent("No matching packages in Service.");
    await user.click(screen.getByRole("button", { name: "Clear filter" }));
    expect(find).toHaveFocus();

    await user.click(screen.getByRole("radio", { name: /App/ }));
    await user.click(screen.getByRole("button", { name: "Read the OFL-1.1 notice for @fontsource/jetbrains-mono" }));
    expect(screen.getByText(/SIL OPEN FONT LICENSE Version 1.1/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Hide the OFL-1.1 notice for @fontsource/jetbrains-mono" }));
    expect(screen.queryByText(/SIL OPEN FONT LICENSE Version 1.1/)).toBeNull();

    screen.getByRole("button", { name: "System" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "View" })).toHaveFocus();

    await user.tab();
    expect(screen.getByRole("button", { name: "Read the app data notice" })).toHaveFocus();
  });

  it("moves focus on click open/return and does not steal focus when another element holds focus", async () => {
    const user = userEvent.setup();
    function OutsideHarness() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setOpen(true)}>Outside</button>
          {open ? <LicenceLists onBack={() => setOpen(false)} /> : null}
        </>
      );
    }

    const { rerender } = render(<><button type="button">External</button><MaintenanceSection /></>);
    await user.click(await screen.findByRole("button", { name: "View" }));
    expect(screen.getByRole("button", { name: "System" })).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "System" }));
    expect(screen.getByRole("button", { name: "View" })).toHaveFocus();

    const external = screen.getByRole("button", { name: "External" });
    fireEvent.click(screen.getByRole("button", { name: "View" }));
    external.focus();
    fireEvent.click(screen.getByRole("button", { name: "System" }));
    expect(external).toHaveFocus();
    expect(screen.getByRole("button", { name: "View" })).not.toHaveFocus();

    rerender(<OutsideHarness />);
    const outside = screen.getByRole("button", { name: "Outside" });
    outside.focus();
    fireEvent.click(outside);
    expect(outside).toHaveFocus();
    expect(screen.getByRole("button", { name: "System" })).not.toHaveFocus();
  });

  it("preserves scroll when visible and reveals System or View when clipped or within ring clearance", async () => {
    const user = userEvent.setup();
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;
    let viewTop = 120;
    let systemTop = 80;

    const { container } = render(<div className="settings-scroll"><MaintenanceSection /></div>);
    const scroller = container.querySelector<HTMLElement>(".settings-scroll")!;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this === scroller) return new DOMRect(0, 0, 800, 400);
      if (this.tagName === "BUTTON" && this.textContent === "View") return new DOMRect(0, viewTop, 80, 32);
      if (this.tagName === "BUTTON" && this.textContent === "System") return new DOMRect(0, systemTop, 80, 32);
      return new DOMRect(0, 0, 80, 32);
    });

    await user.click(await screen.findByRole("button", { name: "View" }));
    expect(scrollSpy).not.toHaveBeenCalled();

    scrollSpy.mockClear();
    await user.click(screen.getByRole("button", { name: "System" }));
    expect(screen.getByRole("button", { name: "View" })).toHaveFocus();
    expect(scrollSpy).not.toHaveBeenCalled();

    systemTop = 2; // top < scrollerRect.top + pad (6px)
    scrollSpy.mockClear();
    await user.click(screen.getByRole("button", { name: "View" }));
    expect(screen.getByRole("button", { name: "System" })).toHaveFocus();
    expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });

    viewTop = 366; // bottom = 398 > scrollerRect.bottom - pad (394px)
    scrollSpy.mockClear();
    await user.click(screen.getByRole("button", { name: "System" }));
    expect(screen.getByRole("button", { name: "View" })).toHaveFocus();
    expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
  });
});

describe("UX-751: Open-source licences empty search state and recovery", () => {
  it("keeps a persistent live status node across App and Service 0-result searches and clears it on recovery", async () => {
    const user = userEvent.setup();
    render(<LicenceLists onBack={() => undefined} />);

    const status = screen.getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");
    expect(status).toHaveTextContent("");

    const find = screen.getByRole("textbox", { name: "Find a package" });
    await user.type(find, "no-such-package");
    expect(find).toHaveFocus();
    expect(status).toHaveTextContent("No matching packages in App.");

    await user.click(screen.getByRole("button", { name: "Clear filter" }));
    expect(find).toHaveValue("");
    expect(find).toHaveFocus();
    expect(status).toHaveTextContent("");
    expect(screen.queryByRole("button", { name: "Clear filter" })).toBeNull();

    await user.click(screen.getByRole("radio", { name: /Service/ }));
    await user.type(find, "no-such-crate");
    expect(find).toHaveFocus();
    expect(status).toHaveTextContent("No matching packages in Service.");

    await user.tab();
    expect(screen.getByRole("button", { name: "Clear filter" })).toHaveFocus();
    await user.keyboard(" ");
    expect(find).toHaveValue("");
    expect(find).toHaveFocus();
    expect(status).toHaveTextContent("");
    expect(within(screen.getByRole("table", { name: "Packages" })).getAllByRole("row").length).toBeGreaterThan(1);
  });

  it("handles 1-result, many-result, case-insensitive, and keyboard Enter Clear filter on App and Service", async () => {
    const user = userEvent.setup();
    render(<LicenceLists onBack={() => undefined} />);

    const status = screen.getByRole("status");
    const find = screen.getByRole("textbox", { name: "Find a package" });
    const table = screen.getByRole("table", { name: "Packages" });

    await user.type(find, "JETBRAINS");
    expect(status).toHaveTextContent("");
    expect(screen.queryByRole("button", { name: "Clear filter" })).toBeNull();
    expect(within(table).getAllByRole("row")).toHaveLength(2);

    await user.clear(find);
    await user.type(find, "codemirror");
    expect(within(table).getAllByRole("row").length).toBeGreaterThan(2);
    expect(status).toHaveTextContent("");

    await user.click(screen.getByRole("radio", { name: /Service/ }));
    await user.clear(find);
    await user.type(find, "AXUM");
    expect(within(table).getAllByRole("row")).toHaveLength(2);
    expect(status).toHaveTextContent("");

    await user.clear(find);
    await user.type(find, "tokio");
    expect(within(table).getAllByRole("row").length).toBeGreaterThan(2);
    expect(status).toHaveTextContent("");

    await user.type(find, "-unmatched");
    expect(status).toHaveTextContent("No matching packages in Service.");
    await user.tab();
    expect(screen.getByRole("button", { name: "Clear filter" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(find).toHaveFocus();
    expect(find).toHaveValue("");
    expect(status).toHaveTextContent("");
  });
});
