import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import type { Project } from "../../../../../generated/Project";
import { useConnection } from "../../../../../product/state/connection";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { NeedsYouInbox, resetInboxContinuity } from "../../../needsyou/NeedsYouInbox";
import { CrewSettingsSection } from "../CrewSettings";
import { crewApi } from "../api";
import { inApp } from "../test-support";

const initialInnerWidth = window.innerWidth;
const initialInnerHeight = window.innerHeight;
const initialUiSize = useUi.getState().typography.uiSize;

function setViewport(width: number, height: number, uiSize: 14 | 16 | 18 | 20) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: height });
  document.documentElement.style.setProperty("zoom", uiSize === 16 ? "" : String(uiSize / 16));
  useUi.setState((state) => ({ typography: { ...state.typography, uiSize } }));
}

let mock: MockApi;

beforeEach(async () => {
  resetInboxContinuity();
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  window.localStorage.clear();
  useWorkspace.setState({
    projects: {
      data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project],
      loading: false,
      error: null,
    },
  });
  await inApp(false);
});

afterEach(() => {
  cleanup();
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: initialInnerWidth });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: initialInnerHeight });
  document.documentElement.style.removeProperty("zoom");
  document.documentElement.style.removeProperty("--ar-override-max-width");
  document.documentElement.style.removeProperty("--ar-override-max-height");
  act(() => {
    useUi.setState((state) => ({ typography: { ...state.typography, uiSize: initialUiSize } }));
  });
});

async function openSettingsAreas(scenario: `crew-areas${"" | `-${string}`}` = "crew-areas-tripped") {
  mock.reset(scenario);
  window.location.hash = "#/settings/crew/areas?repo=p-app";
  const user = userEvent.setup();
  const view = render(<CrewSettingsSection />);
  await screen.findByRole("heading", { name: "Autopilot by area" });
  return { user, view };
}

const rowOf = (area: string) =>
  within(screen.getByRole("table", { name: "Autopilot by area" }))
    .getByText(area, { selector: "b" })
    .closest('[role="row"]') as HTMLElement;

describe("UX-603: approval override menu responsive width, wrapping, scrolling, and safeguards", () => {
  it.each([
    [320, 14, 349],
    [320, 16, 304],
    [320, 18, 268],
    [320, 20, 240],
    [390, 14, 408],
    [390, 16, 374],
    [390, 18, 330],
    [390, 20, 296],
    [900, 14, 408],
    [900, 20, 408],
    [1400, 16, 408],
    [1400, 20, 408],
  ] as const)("at %ipx width and UI size %i caps menu width to %ipx local (preserving 408px on desktop)", async (width, uiSize, expected) => {
    setViewport(width, 844, uiSize);
    const { user } = await openSettingsAreas();
    const panel = screen.getByRole("region", { name: "Why web/auth moved from Full to On" });
    await user.click(within(panel).getByRole("button", { name: "Override… web/auth" }));
    const menu = await screen.findByRole("menu", { name: "web/auth override" });
    expect(menu.style.minWidth).toBe(`${expected}px`);
    expect(document.documentElement.style.getPropertyValue("--ar-override-max-width")).toBe(`${expected}px`);
    const scale = uiSize / 16;
    expect(expected * scale).toBeLessThanOrEqual(width - 16 * scale + 0.01);
  });

  it("opens from the narrow footer trigger in Settings at 320x844 @ size 20 with all choices, explanations, keyboard wrap, and Escape focus return", async () => {
    setViewport(320, 844, 20);
    const { user } = await openSettingsAreas();
    const footerWrap = document.querySelector(".ar-narrow") as HTMLElement;
    const footerTrigger = within(footerWrap).getByRole("button", { name: "Override… web/auth" });
    footerTrigger.focus();
    await user.keyboard("{Enter}");

    const menu = await screen.findByRole("menu", { name: "web/auth override" });
    expect(menu.style.minWidth).toBe("240px");
    expect(document.documentElement.style.getPropertyValue("--ar-override-max-width")).toBe("240px");
    expect(document.documentElement.style.getPropertyValue("--ar-override-max-height")).toBe("659px");
    expect(menu).toHaveTextContent("web/auth is on On. What should it follow?");
    expect(menu).toHaveTextContent("Full, your ceiling. Needs an acknowledgement; a new trip clears it");
    expect(menu).toHaveTextContent("Everything in web/auth waits for you");
    expect(menu).toHaveTextContent("Only you can change this. Never above the ceiling.");

    const items = within(menu).getAllByRole("menuitem");
    expect(items.map((item) => item.getAttribute("aria-label"))).toEqual(["Follow the record", "Keep the ceiling", "Off"]);
    expect(items[0]).toHaveAttribute("aria-current", "true");
    expect(items[0]).toHaveFocus();

    await user.keyboard("{ArrowUp}");
    expect(items[2]).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(items[0]).toHaveFocus();

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(footerTrigger).toHaveFocus();
    await waitFor(() => {
      expect(document.documentElement.style.getPropertyValue("--ar-override-max-width")).toBe("");
      expect(document.documentElement.style.getPropertyValue("--ar-override-max-height")).toBe("");
    });
  });

  it("opens from the overridden row trigger in Settings, caps vertical height on short viewports, and preserves confirmation safeguards", async () => {
    setViewport(320, 320, 20);
    const { user } = await openSettingsAreas();
    const spy = vi.spyOn(crewApi, "overrideArea");
    await user.click(within(screen.getByRole("region", { name: "Why web/auth moved from Full to On" })).getByRole("button", { name: "Override… web/auth" }));
    await user.click(await screen.findByRole("menuitem", { name: "Keep the ceiling" }));
    const dialog = await screen.findByRole("dialog", { name: "Keep the ceiling for web/auth?" });
    const confirm = within(dialog).getByRole("button", { name: "Keep the ceiling" });
    expect(confirm).toBeDisabled();
    expect(spy).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("checkbox"));
    await user.click(confirm);
    await waitFor(() => expect(within(rowOf("web/auth")).getByRole("button", { name: "Override… web/auth" })).toBeVisible());

    const rowTrigger = within(rowOf("web/auth")).getByRole("button", { name: "Override… web/auth" });
    await user.click(rowTrigger);
    const menu = await screen.findByRole("menu", { name: "web/auth override" });
    expect(menu.style.minWidth).toBe("240px");
    expect(document.documentElement.style.getPropertyValue("--ar-override-max-height")).toBe("240px");
    expect(within(menu).getByRole("menuitem", { name: "Keep the ceiling" })).toHaveAttribute("aria-current", "true");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(rowTrigger).toHaveFocus();
  });

  it("caps the shared Needs you override menu to scaled phone bounds, restores focus on Escape, and preserves confirmation safeguards", async () => {
    setViewport(320, 844, 20);
    mock.reset("crew-areas-tripped");
    window.location.hash = "";
    const user = userEvent.setup();
    render(<NeedsYouInbox />);
    const item = (await screen.findByText("web/auth moved from Full to On: 2 reverts in 14 days. Review or override.")).closest("li") as HTMLElement;
    const trigger = within(item).getByRole("button", { name: /^Override/ });
    await user.click(trigger);

    const menu = await screen.findByRole("menu", { name: "web/auth override" });
    expect(menu.style.minWidth).toBe("240px");
    expect(document.documentElement.style.getPropertyValue("--ar-override-max-width")).toBe("240px");
    expect(menu).toHaveTextContent("Full, your ceiling. Needs an acknowledgement; a new trip clears it");
    expect(menu).toHaveTextContent("Only you can change this. Never above the ceiling.");

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(trigger).toHaveFocus();

    await user.click(trigger);
    const spy = vi.spyOn(crewApi, "overrideArea");
    await user.click(within(await screen.findByRole("menu", { name: "web/auth override" })).getByRole("menuitem", { name: "Off" }));
    const dialog = await screen.findByRole("dialog", { name: "Turn web/auth off?" });
    expect(within(dialog).getByRole("button", { name: "Turn it off" })).toBeDisabled();
    expect(spy).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("checkbox", { name: "I understand that everything in web/auth will wait for me." }));
    await user.click(within(dialog).getByRole("button", { name: "Turn it off" }));
    await waitFor(() => expect(spy).toHaveBeenCalledWith(expect.objectContaining({ area: "web/auth", choice: "off", acknowledged: true })));
  });

  it("wraps headings, option explanations, and footer inside the scaled override menu and allows vertical scrolling", () => {
    const autopilotCss = readFileSync(join(process.cwd(), "src/features/crew/autopilot/approvals/autopilot.css"), "utf8");
    const popoversCss = readFileSync(join(process.cwd(), "src/product/ui/styles/popovers-toasts.css"), "utf8");
    expect(autopilotCss).toMatch(/\.popup-menu\[aria-label\$=" override"\]\s*\{[^}]*max-width:\s*var\(--ar-override-max-width/s);
    expect(autopilotCss).toMatch(/\.popup-menu\[aria-label\$=" override"\]\s*\{[^}]*max-height:\s*min\(520px,\s*var\(--ar-override-max-height/s);
    expect(autopilotCss).toMatch(/\.popup-menu\[aria-label\$=" override"\]\s+\.menu-heading\s*\{[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(autopilotCss).toMatch(/\.popup-menu\[aria-label\$=" override"\]\s*>\s*button\s*\{[^}]*white-space:\s*normal;/s);
    expect(autopilotCss).toMatch(/\.ar-opt small\s*\{[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(popoversCss).toMatch(/\.popup-menu\s*\{[^}]*overflow-y:\s*auto;/s);
  });
});
