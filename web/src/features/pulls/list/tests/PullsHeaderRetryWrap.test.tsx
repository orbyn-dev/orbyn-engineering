import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import type { PullDetailsResponse, PullList, PullListEntry } from "../../../../api/types";
import { forgetKept } from "../../../../lib/keptData";
import { useConnection } from "../../../../product/state/connection";
import { applyTheme, useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { setViewportWidth } from "../../../../test-support";
import { PullsPage } from "../PullsPage";

const PULLS_CSS = readFileSync(join(process.cwd(), "src/features/pulls/pulls.css"), "utf8");
const PULLS_PAGES_CSS = readFileSync(join(process.cwd(), "src/features/pulls/styles/pulls-pages.css"), "utf8");
const BASE_CSS = readFileSync(join(process.cwd(), "src/styles/base.css"), "utf8");
const TOKENS_CSS = readFileSync(join(process.cwd(), "src/styles/tokens.css"), "utf8");

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const makeEntry = (number: number): PullListEntry => ({
  project_id: "p",
  pull: {
    number,
    title: `Pull ${number}`,
    url: `https://github.com/o/r/pull/${number}`,
    state: "open",
    draft: false,
    labels: [],
    head: `feat/${number}`,
    base: "main",
    author: "riley",
    updated_at: null,
    review_state: null,
    checks_state: "pass",
    checks: { total: 2, passing: 2, failing: 0, running: 0, failing_names: [] },
  },
});

const detailsPayload: PullDetailsResponse = {
  details: [
    {
      project_id: "p",
      number: 1,
      requested_reviewers: [{ name: "sam", kind: "user" }],
      comment_count: 3,
      viewer_review_state: "commented",
    } as PullDetailsResponse["details"][number],
  ],
  paused: [],
};

const signedInForge = {
  id: "github",
  name: "GitHub",
  program: "gh",
  installed: true,
  version: null,
  signed_in: true,
  enabled: true,
  accounts: ["me"],
  viewer: "me",
  problem: null,
};

const initialTypography = useUi.getState().typography;

function resetRoot() {
  const root = document.documentElement;
  root.removeAttribute("style");
  for (const key of Object.keys(root.dataset)) delete root.dataset[key];
}

beforeEach(() => {
  forgetKept();
  window.location.hash = "#/pulls";
  resetRoot();
  useUi.setState({ toasts: [], darkPreset: null, lightPreset: null, customColors: {}, typography: initialTypography });
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  useWorkspace.setState({ projects: { status: "ready", data: [{ id: "p", name: "Alpha", path: "/a" }], error: null } } as never);
  vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [makeEntry(1)], failed: [] } satisfies PullList);
  vi.spyOn(pullsApi, "forges").mockResolvedValue([signedInForge]);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setViewportWidth(1200);
  resetRoot();
  useUi.setState({ toasts: [], darkPreset: null, lightPreset: null, customColors: {}, typography: initialTypography });
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  window.location.hash = "";
});

describe("UX-702: Pulls header Retry wrapping and focus ring clearance", () => {
  it("wraps .page-actions, .pulls-upd-details, and narrow .pulls-upd without clipping focus outlines", () => {
    expect(PULLS_PAGES_CSS).toMatch(
      /\.pulls-page\s*>\s*\.page-bar\s+\.page-actions\s*\{[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*gap:\s*6px 8px;/s,
    );
    expect(PULLS_PAGES_CSS).toMatch(
      /\.pulls-upd\.pulls-upd-details\s*\{[^}]*display:\s*inline-flex;[^}]*flex-wrap:\s*wrap;[^}]*align-items:\s*center;[^}]*max-width:\s*100%;[^}]*white-space:\s*normal;/s,
    );
    expect(PULLS_PAGES_CSS).toMatch(
      /@media\s*\(max-width:\s*640px\)\s*\{[\s\S]*?\.pulls-page\s*>\s*\.topbar\.page-bar\s*\{[^}]*row-gap:\s*4px;[^}]*padding-bottom:\s*6px;/s,
    );
    expect(PULLS_PAGES_CSS).toMatch(
      /@container\s+pulls-page\s*\(max-width:\s*640px\)\s*\{[\s\S]*?\.pulls-page\s*>\s*\.topbar\.page-bar\s*\{[^}]*row-gap:\s*4px;[^}]*padding-bottom:\s*6px;[\s\S]*?\.pulls-page\s*>\s*\.page-bar\s+\.pulls-upd\s*\{[^}]*white-space:\s*normal;[^}]*max-width:\s*100%;/s,
    );
    expect(PULLS_CSS).toMatch(/\.pulls-upd-phone\s*\{[^}]*margin:\s*0 16px 8px;/s);
    expect(PULLS_PAGES_CSS).toMatch(/\.pulls-upd\.pulls-upd-details\.pulls-upd-phone\s*\{[^}]*max-width:\s*calc\(100% - 32px\);/s);

    expect(BASE_CSS).toMatch(/button:focus-visible[\s\S]*outline:\s*2px solid var\(--color-focus\);[\s\S]*outline-offset:\s*2px;/);
    expect(TOKENS_CSS).toMatch(/:root\s*\{[\s\S]*--color-focus:/);
    expect(TOKENS_CSS).toMatch(/:root\[data-theme="dark"\]\s*\{[\s\S]*--color-focus:/);
    expect(TOKENS_CSS).toMatch(/:root\[data-theme="dark"\]\[data-preset="dim"\]\s*\{[\s\S]*--color-focus:/);
  });

  it.each([
    { width: 600, uiSize: 16, theme: "light" as const, preset: null, expectedZoom: "" },
    { width: 600, uiSize: 18, theme: "dark" as const, preset: null, expectedZoom: "1.125" },
    { width: 600, uiSize: 20, theme: "dark" as const, preset: "dim" as const, expectedZoom: "1.25" },
    { width: 640, uiSize: 14, theme: "light" as const, preset: null, expectedZoom: "0.875" },
    { width: 640, uiSize: 20, theme: "dark" as const, preset: "dim" as const, expectedZoom: "1.25" },
  ])(
    "keeps header status, Retry button, Tab order, and UX-699 recovery intact at $width px (size $uiSize, $theme/$preset)",
    async ({ width, uiSize, theme, preset, expectedZoom }) => {
      setViewportWidth(width);
      useUi.setState({
        darkPreset: preset,
        typography: { ...initialTypography, uiSize },
      });
      applyTheme(theme);
      expect(document.documentElement.style.getPropertyValue("zoom")).toBe(expectedZoom);

      const detailsSpy = vi.spyOn(pullsApi, "details");
      detailsSpy.mockRejectedValueOnce(new ApiFailure("bad_gateway", "details down", 502));
      const retryDeferred = deferred<PullDetailsResponse>();
      detailsSpy.mockImplementationOnce(() => retryDeferred.promise);

      const user = userEvent.setup();
      render(<PullsPage initialView="table" />);
      await screen.findByText("Pull 1");

      const retry = await screen.findByRole("button", { name: "Retry loading details" });
      const detailsGroup = retry.closest(".pulls-upd.pulls-upd-details");
      const pageActions = retry.closest(".page-actions");
      const pageBar = retry.closest(".topbar.page-bar");

      expect(detailsGroup).not.toBeNull();
      expect(detailsGroup).toHaveTextContent("Details unavailable · Retry");
      expect(pageActions).not.toBeNull();
      expect(pageBar).not.toBeNull();
      expect(pageBar!.closest(".pulls-page")).not.toBeNull();

      const backBtn = screen.getByRole("button", { name: "Back to Reviews" });
      const gateBtn = screen.getByRole("button", { name: "Review gate" });
      const status = screen.getByRole("status");
      const refreshBtn = screen.getByRole("button", { name: "Refresh" });

      expect(pageActions).toContainElement(backBtn);
      expect(pageActions).toContainElement(gateBtn);
      expect(pageActions).toContainElement(detailsGroup as HTMLElement);
      expect(pageActions).toContainElement(status);
      expect(pageActions).toContainElement(refreshBtn);

      gateBtn.focus();
      await user.tab();
      expect(retry).toHaveFocus();
      await user.tab();
      expect(refreshBtn).toHaveFocus();
      await user.tab({ shift: true });
      expect(retry).toHaveFocus();

      await user.keyboard("{Enter}");
      expect(detailsSpy).toHaveBeenCalledTimes(2);
      expect(detailsSpy.mock.calls[1]?.[0].fresh).toBe(true);

      await act(async () => {
        retryDeferred.resolve(detailsPayload);
        await retryDeferred.promise;
      });
      await waitFor(() => expect(screen.queryByRole("button", { name: "Retry loading details" })).toBeNull());
      expect(refreshBtn).toHaveFocus();
    },
  );
});
