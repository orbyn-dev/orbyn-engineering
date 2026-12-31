import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";

let mock: MockApi;
beforeEach(() => { mock = installMockFetch(); useConnection.setState({ offline: false }); });
afterEach(() => { vi.unstubAllGlobals(); useConnection.setState({ offline: false }); });

const puts = () => wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");

async function openCodexEdit(scenario: string) {
  mock.reset(scenario as never);
  await useWorkspace.getState().refreshEngines();
  const user = userEvent.setup();
  render(<ProvidersSection />);
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: "Open Codex" }));
  await screen.findByRole("heading", { level: 2, name: "Codex" });
  await user.click(await screen.findByRole("tab", { name: "Advanced" }));
  await screen.findByRole("tabpanel");
  await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
  return user;
}

function interceptPuts() {
  let resolveFirst!: (response: Response) => void;
  const firstGate = new Promise<Response>((res) => { resolveFirst = res; });
  let releaseSecond!: () => void;
  const secondGate = new Promise<void>((res) => { releaseSecond = res; });
  let holdSecond = false;
  let count = 0;
  const prevFetch = globalThis.fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (String(url) === "/api/engines/codex/config" && (init?.method ?? "GET") === "PUT") {
      count += 1;
      if (count === 1) return firstGate;
      if (count === 2 && holdSecond) {
        const reply = await prevFetch(url, init);
        await secondGate;
        return reply;
      }
    }
    return prevFetch(url, init);
  }));
  return {
    resolveFirst: (status: number, body: unknown) => resolveFirst(new Response(JSON.stringify(body), { status })),
    holdSecond: () => { holdSecond = true; return releaseSecond; },
  };
}

describe("MCP and Config Apply inline feedback and keyboard focus (UX-727, UX-730)", () => {
  it("shows inline failure beside Apply changes, blocks duplicate in-flight requests, keeps focus for immediate Enter retry, and focuses inline status on success", async () => {
    const user = await openCodexEdit("providers-codex-mcp");
    await user.click(await screen.findByRole("button", { name: "Remove linear" }));
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "MCP server changes" });

    const { resolveFirst } = interceptPuts();
    const applyBtn = screen.getByRole("button", { name: "Apply changes" });
    applyBtn.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(puts()).toHaveLength(1));

    // Apply stays focusable with aria-disabled/aria-busy so focus is not dropped to document.body.
    expect(applyBtn).not.toBeDisabled();
    expect(applyBtn).toHaveAttribute("aria-disabled", "true");
    expect(applyBtn).toHaveAttribute("aria-busy", "true");
    expect(applyBtn).toHaveFocus();

    // Duplicate Enter, Space, and click while pending do not send a second PUT.
    await user.keyboard("{Enter}");
    await user.keyboard(" ");
    fireEvent.click(applyBtn);
    expect(puts()).toHaveLength(1);

    resolveFirst(500, { code: "internal_error", message: "Temporary write failure" });
    const errorRegion = (await screen.findByText("Couldn't write the profile")).closest("[data-config-error]") as HTMLElement;
    expect(errorRegion).toBeVisible();
    expect(errorRegion).toHaveAttribute("role", "alert");
    expect(errorRegion).toHaveAttribute("data-config-notice-placement", "inline");
    expect(within(errorRegion).getByText("Temporary write failure")).toBeVisible();
    expect(screen.getAllByText("Couldn't write the profile")).toHaveLength(1);
    expect(document.querySelectorAll('[data-config-error="alert"]')).toHaveLength(1);
    expect(applyBtn.compareDocumentPosition(errorRegion) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    // Queued edits and preview stay intact, and focus remains on Apply changes for immediate retry.
    expect(document.querySelector("[data-mcp-pending]")).toHaveTextContent("Remove linear");
    expect(screen.getByRole("table", { name: "MCP server changes" })).toBeVisible();
    expect(applyBtn).toBeEnabled();
    expect(applyBtn).not.toHaveAttribute("aria-disabled");
    expect(applyBtn).toHaveFocus();

    // Immediate Enter retries and moves focus to the inline status right below the MCP section.
    await user.keyboard("{Enter}");
    const statusRegion = (await screen.findByText("Written · 1 change")).closest("[data-config-error]") as HTMLElement;
    expect(statusRegion).toBeVisible();
    expect(statusRegion).toHaveAttribute("role", "status");
    expect(statusRegion).toHaveAttribute("data-config-notice-placement", "inline");
    expect(screen.getAllByText("Written · 1 change")).toHaveLength(1);
    expect(document.querySelectorAll('[data-config-error="ok"]')).toHaveLength(1);
    const mcpSection = document.querySelector("[data-config-mcp]") as HTMLElement;
    expect(mcpSection.compareDocumentPosition(statusRegion) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Apply changes" })).toBeNull();
    await waitFor(() => expect(statusRegion).toHaveFocus());
  });

  it("never steals focus if the user intentionally moved focus elsewhere while Apply failed or succeeded", async () => {
    const user = await openCodexEdit("providers-codex-mcp");
    await user.click(await screen.findByRole("button", { name: "Remove linear" }));
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "MCP server changes" });

    const { resolveFirst, holdSecond } = interceptPuts();
    const applyBtn = screen.getByRole("button", { name: "Apply changes" });
    applyBtn.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(puts()).toHaveLength(1));

    const allProvidersBtn = screen.getByRole("button", { name: "All providers" });
    allProvidersBtn.focus();
    resolveFirst(500, { code: "internal_error", message: "Disk busy" });
    expect(await screen.findByText("Couldn't write the profile")).toBeVisible();
    expect(allProvidersBtn).toHaveFocus();

    const releaseSecond = holdSecond();
    applyBtn.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(puts()).toHaveLength(2));
    allProvidersBtn.focus();
    releaseSecond();

    const successTitle = await screen.findByText("Written · 1 change");
    expect(successTitle).toBeVisible();
    expect(allProvidersBtn).toHaveFocus();
    expect(successTitle.closest("[data-config-error]")).not.toHaveFocus();
  });

  it("places managed-key apply errors and success inline and preserves keyboard retry focus", async () => {
    const user = await openCodexEdit("providers");
    const model = await screen.findByRole("textbox", { name: "Model value" });
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });

    const { resolveFirst } = interceptPuts();
    const applyBtn = screen.getByRole("button", { name: "Apply changes" });
    applyBtn.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(puts()).toHaveLength(1));
    resolveFirst(500, { code: "internal_error", message: "Write failed" });

    expect((await screen.findByText("Couldn't write the profile")).closest("[data-config-error]")).toHaveAttribute("data-config-notice-placement", "inline");
    expect(applyBtn).toHaveFocus();

    await user.keyboard("{Enter}");
    const statusRegion = (await screen.findByText("Written · 1 change")).closest("[data-config-error]") as HTMLElement;
    expect(statusRegion).toHaveAttribute("data-config-notice-placement", "inline");
    await waitFor(() => expect(statusRegion).toHaveFocus());
  });

  it("renders inline preview errors even while a 409 conflict panel is open", async () => {
    const user = await openCodexEdit("providers-config-conflict");
    const model = await screen.findByRole("textbox", { name: "Model value" });
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await user.click(await screen.findByRole("button", { name: "Apply changes" }));
    await screen.findByText("Conflict: model differs");
    mock.fail("/api/engines/codex/config/preview", 1, 400, "invalid_input", "Preview rejected during conflict", "POST");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const region = (await screen.findByText("Couldn't preview the change")).closest("[data-config-error]") as HTMLElement;
    expect(region).toBeVisible();
    expect(region).toHaveAttribute("data-config-notice-placement", "inline");
  });
});
