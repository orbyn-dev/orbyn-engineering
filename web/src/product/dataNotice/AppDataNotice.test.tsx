import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { AppDataNoticeButton, AppDataNoticePanel, APP_DATA_NOTICE } from "./AppDataNotice";

/** A screen that opens the notice the way Settings → About and the Welcome page do. */
function Host({ panel = true }: { panel?: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <AppDataNoticeButton open={open} onToggle={() => setOpen(!open)} />
      {panel && open ? <AppDataNoticePanel /> : null}
    </>
  );
}

describe("the app data-handling notice", () => {
  it("carries a dated version and records the prior owner approval", () => {
    expect(APP_DATA_NOTICE).toContain("Version 2026-12-14");
    expect(APP_DATA_NOTICE).toContain("Version 2026-12-05");
    expect(APP_DATA_NOTICE).toContain("for that version alone");
    expect(APP_DATA_NOTICE).toContain("APPROVED AS AN APP DATA-HANDLING NOTICE");
  });

  it("names the sections a person needs: local storage, recipients, automatic requests, optional export, browser profiles", () => {
    for (const heading of [
      "WHAT STAYS ON THIS COMPUTER",
      "RETENTION AND DELETION",
      "WHAT YOU SEND BY CHOOSING IT",
      "WHAT THE APP REQUESTS WITHOUT ASKING",
      "OPEN TELEMETRY EXPORT (OPTIONAL)",
      "BROWSER PROFILES",
      "WHAT THIS NOTICE DOES NOT DECIDE",
    ]) {
      expect(APP_DATA_NOTICE).toContain(heading);
    }
  });

  it("omits internal owner TODOs and raw source file:line tables from the user-facing notice", () => {
    expect(APP_DATA_NOTICE).toMatch(/It is not a legal\r?\nprivacy policy/);
    expect(APP_DATA_NOTICE).toContain("Background checks");
    expect(APP_DATA_NOTICE).not.toContain("Check for updates automatically");
    expect(APP_DATA_NOTICE).not.toContain("see section 8");
    expect(APP_DATA_NOTICE).not.toContain("OPEN QUESTIONS FOR THE OWNER");
    expect(APP_DATA_NOTICE).not.toContain("DELIBERATELY NOT FILLED IN");
    expect(APP_DATA_NOTICE).not.toContain("WHERE EACH STATEMENT COMES FROM");
    expect(APP_DATA_NOTICE).not.toContain("crates/orbyn-core/src/");
    expect(APP_DATA_NOTICE).not.toContain("web/src/");
  });

  it("distinguishes browser and WebView storage from the service folder and its retention", () => {
    expect(APP_DATA_NOTICE).toContain("The local service keeps its data in one folder");
    expect(APP_DATA_NOTICE).toContain("browser or desktop WebView");
    expect(APP_DATA_NOTICE).toContain("localStorage");
    expect(APP_DATA_NOTICE).toContain("sessionStorage");
    expect(APP_DATA_NOTICE).toContain("Terminal input history");
    expect(APP_DATA_NOTICE).toContain("not removed by Maintenance");
  });

  it("discloses session continuity, Inspect artifact, and Private security review handling", () => {
    for (const phrase of [
      "Session plans and continuity",
      "Crew step assignments",
      "linked continuations",
      "Solo plan receipts",
      "request body rather than the URL",
      "Evidence notes stay in local history only",
      "plaintext draft file",
      "Since you left",
      "no message text",
      "first-send recovery",
      "no file contents",
      "Inspect artifact",
      "headers in memory only",
      "no execution or network transfer",
      "Private security review",
      "explicit person confirmation",
      "30 days",
      "Delete report",
      "shared Activity, Memory",
    ]) {
      expect(APP_DATA_NOTICE).toContain(phrase);
    }
  });

  it("offers a named control that says whether the document below is open", async () => {
    const user = userEvent.setup();
    render(<Host />);
    const button = screen.getByRole("button", { name: "Read the app data notice" });
    expect(button).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText(/APPROVED AS AN APP DATA-HANDLING NOTICE/)).toBeNull();
    await user.click(button);
    expect(screen.getByRole("button", { name: "Hide the app data notice" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(/APPROVED AS AN APP DATA-HANDLING NOTICE/)).toBeVisible();
  });

  it("opens from the keyboard", async () => {
    const user = userEvent.setup();
    render(<Host />);
    screen.getByRole("button", { name: "Read the app data notice" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Hide the app data notice" })).toBeVisible();
    expect(screen.getByText(/Version 2026-12-14/)).toBeVisible();
  });

  it("draws the document itself, not a summary of it", () => {
    render(<AppDataNoticePanel />);
    expect(screen.getByText(/APPROVED AS AN APP DATA-HANDLING NOTICE/).textContent).toBe(APP_DATA_NOTICE);
  });
});
