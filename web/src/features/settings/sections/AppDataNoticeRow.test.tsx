import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { wire } from "../../../wire.test-support";
import { MaintenanceSection } from "../maintenance/Maintenance";

const noticeRow = () => screen.queryByText("App data notice")?.closest(".setting-line") ?? null;

describe("the About page's App data notice row", () => {
  it("sits beside the licence row and opens the document when read", async () => {
    installMockFetch();
    const user = userEvent.setup();
    render(<MaintenanceSection />);
    expect(await screen.findByText("Open-source licences")).toBeVisible();
    expect(noticeRow()).toHaveTextContent("App data notice");

    const read = screen.getByRole("button", { name: "Read the app data notice" });
    expect(read).toHaveAttribute("aria-expanded", "false");
    await user.click(read);

    expect(screen.getByRole("button", { name: "Hide the app data notice" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(/APPROVED AS AN APP DATA-HANDLING NOTICE/)).toBeVisible();
    expect(screen.getByText(/Version 2026-12-05/)).toBeVisible();
  });

  it("reads offline: the document is in the app, so no request fetches it", async () => {
    installMockFetch();
    const user = userEvent.setup();
    render(<MaintenanceSection />);
    await user.click(await screen.findByRole("button", { name: "Read the app data notice" }));
    expect(screen.getByText(/BROWSER PROFILES/)).toBeVisible();
    expect(wire().some((call) => call.path.includes("notice"))).toBe(false);
  });
});
