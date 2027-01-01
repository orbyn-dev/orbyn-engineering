import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import * as api from "../api";
import { VaultSection } from "./VaultSection";

const secret = (...parts: string[]) => parts.join("");
let mock: MockApi;
beforeEach(() => { mock = installMockFetch(); });
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

describe("Settings › Vault & Redaction (#4638)", () => {
  it("creates items via + Add item, masks previews with zero plaintext in default DOM, and filters by category & search", async () => {
    const user = userEvent.setup();
    const [envVal, apiVal, loginVal] = [secret("sk-vault-", "openai-", "4k9a"), secret("ghp_vault_", "github_", "8m2p"), secret("pw-staging-", "atlas-", "7q1w")];
    mock.handle("POST", "/api/vault/items", { name: "GitHub Token", category: "api_token", env_var_name: "GITHUB_TOKEN", secret_value: apiVal, url_or_scope: "https://api.github.com" });
    mock.handle("POST", "/api/vault/items", { name: "staging.atlas.test", category: "login", username_or_hint: "qa-bot", secret_value: loginVal });
    const { container } = render(<VaultSection />);
    await screen.findByText("GITHUB_TOKEN");
    expect(container.textContent).not.toContain(apiVal);
    expect(container.textContent).not.toContain(loginVal);
    expect(screen.getByText("••••8m2p")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Add item" }));
    const dialog = await screen.findByRole("dialog", { name: "Add vault item" });
    await user.selectOptions(within(dialog).getByLabelText("Category"), "env_secret");
    await user.type(within(dialog).getByLabelText("Name"), "OpenAI");
    await user.type(within(dialog).getByLabelText("Env var key (optional)"), "OPENAI_API_KEY");
    await user.type(within(dialog).getByLabelText("Secret value"), envVal);
    await user.click(within(dialog).getByRole("button", { name: "Encrypt & save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByText("••••4k9a")).toBeVisible();
    expect(container.textContent).not.toContain(envVal);
    const tabs = screen.getByRole("tablist", { name: "Vault categories" });
    await user.click(within(tabs).getByRole("tab", { name: /Env secrets\s*1/ }));
    expect(screen.queryByText("GITHUB_TOKEN")).toBeNull();
    await user.click(within(tabs).getByRole("tab", { name: /All\s*3/ }));
    await user.type(screen.getByRole("searchbox", { name: "Filter vault items" }), "github");
    expect(screen.getByText("GITHUB_TOKEN")).toBeVisible();
    expect(screen.queryByText("OPENAI_API_KEY")).toBeNull();
  });

  it("reveals on click, copies without DOM leak, edits, deletes, auto-hides, and keeps Redaction rules collapsible", async () => {
    const user = userEvent.setup();
    const rawVal = secret("sk-reveal-", "secret-", "9x3z");
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    mock.handle("POST", "/api/vault/items", { name: "Stripe Key", category: "env_secret", env_var_name: "STRIPE_SECRET_KEY", secret_value: rawVal });
    const { container } = render(<VaultSection />);
    await screen.findByText("STRIPE_SECRET_KEY");
    await user.click(screen.getByRole("button", { name: "Copy Stripe Key" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(rawVal));
    expect(container.textContent).not.toContain(rawVal);

    await user.click(screen.getByRole("button", { name: "Reveal Stripe Key" }));
    expect(await screen.findByText(rawVal)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Hide Stripe Key" }));
    expect(screen.queryByText(rawVal)).toBeNull();

    const details = screen.getByText("Redaction rules").closest("details") as HTMLDetailsElement;
    expect(details.open).toBe(false);
    fireEvent.click(screen.getByText("Redaction rules"));
    expect(details.open).toBe(true);
    expect(await screen.findByText("Where values are hidden")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Edit Stripe Key" }));
    const edit = await screen.findByRole("dialog", { name: "Edit Stripe Key" });
    await user.clear(within(edit).getByLabelText("Name"));
    await user.type(within(edit).getByLabelText("Name"), "Stripe Live Key");
    await user.click(within(edit).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByText("Stripe Live Key")).toBeVisible();

    vi.useFakeTimers();
    fireEvent.click(screen.getByRole("button", { name: "Reveal Stripe Live Key" }));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(screen.getByText(rawVal)).toBeVisible();
    await act(async () => { vi.advanceTimersByTime(15_100); });
    expect(screen.queryByText(rawVal)).toBeNull();
    vi.useRealTimers();

    await user.click(screen.getByRole("button", { name: "Delete Stripe Live Key" }));
    await user.click(within(await screen.findByRole("dialog", { name: "Delete Stripe Live Key?" })).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByText("STRIPE_SECRET_KEY")).toBeNull());
  });

  it("distinguishes an unreadable Vault from an empty one until retry succeeds", async () => {
    mock.fail("/api/vault/items", 1, 500, "internal", "Storage unavailable.", "GET");
    render(<VaultSection />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    expect(screen.queryByText("No saved secrets yet.")).toBeNull();
    expect(screen.queryByText(/Local Keychain/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Add item" })).toBeNull();
    fireEvent.click(retry);
    expect(await screen.findByText("No saved secrets yet.")).toBeVisible();
  });

  it("renders a flat concise empty state without duplicate Vault heading or 0-count filter strip", async () => {
    const { container } = render(<VaultSection />);
    expect(await screen.findByText("No saved secrets yet.")).toBeVisible();
    expect(container.querySelector("h2.vault-title")).toBeNull();
    expect(container.querySelector(".vault-card")).toBeNull();
    expect(screen.queryByRole("tablist", { name: "Vault categories" })).toBeNull();
    expect(screen.queryByRole("searchbox", { name: "Filter vault items" })).toBeNull();
    expect(screen.getAllByRole("button", { name: "Add item" })).toHaveLength(1);
  });

  it("navigates category tabs with roving tabIndex and Arrow/Home/End keys", async () => {
    const user = userEvent.setup();
    mock.handle("POST", "/api/vault/items", { name: "GitHub Token", category: "api_token", env_var_name: "GITHUB_TOKEN", secret_value: secret("ghp_", "test_", "1234") });
    render(<VaultSection />);
    await screen.findByText("GITHUB_TOKEN");

    const tabs = within(screen.getByRole("tablist", { name: "Vault categories" })).getAllByRole("tab");
    expect(tabs[0]).toHaveAttribute("tabindex", "0");
    expect(tabs.slice(1).every((t) => t.getAttribute("tabindex") === "-1")).toBe(true);

    tabs[0]!.focus();
    await user.keyboard("{ArrowRight}");
    expect(tabs[1]).toHaveFocus();
    expect(tabs[1]).toHaveAttribute("aria-selected", "true");
    expect(tabs[1]).toHaveAttribute("tabindex", "0");
    expect(tabs[0]).toHaveAttribute("tabindex", "-1");

    await user.keyboard("{End}");
    expect(tabs[4]).toHaveFocus();
    expect(tabs[4]).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Home}");
    expect(tabs[0]).toHaveFocus();
    expect(tabs[0]).toHaveAttribute("aria-selected", "true");
  });
});

function prepareOrdering() {
  const writeText = vi.fn(async (_text: string) => {});
  const oldClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  vi.spyOn(api, "listVaultItems").mockResolvedValue({
    backend: "memory",
    cipher: "fixture",
    items: ["A", "B"].map((id) => ({
      id,
      name: `Sample ${id}`,
      category: "contact_info" as const,
      masked_preview: "hidden",
      created_at: "2026-01-01",
      updated_at: "2026-01-01",
    })),
  });
  const pending: Array<{
    id: string;
    signal?: AbortSignal;
    resolve: (value?: string) => void;
    reject: (err: unknown) => void;
  }> = [];
  vi.spyOn(api, "revealVaultItem").mockImplementation(
    (id, signal) =>
      new Promise((resolve, reject) => {
        pending.push({
          id,
          signal,
          resolve: (value) => resolve({ id, secret_value: value ?? `placeholder ${id}` }),
          reject,
        });
      }),
  );
  const { unmount } = render(<VaultSection />);
  return {
    writeText,
    unmount,
    pending,
    release: async (i: number, value?: string) => act(async () => { pending[i]?.resolve(value); }),
    fail: async (i: number, err: unknown) => act(async () => { pending[i]?.reject(err); }),
    restore: () => {
      if (oldClipboard) Object.defineProperty(navigator, "clipboard", oldClipboard);
      else Reflect.deleteProperty(navigator, "clipboard");
    },
  };
}

describe("Vault action ordering (UX-991 / UX-992)", () => {
  for (const late of [true, false]) {
    it(`keeps Hide effective, extra pending read=${late}`, async () => {
      const f = prepareOrdering();
      try {
        const reveal = await screen.findByRole("button", { name: "Reveal Sample A" });
        fireEvent.click(reveal);
        if (late) fireEvent.click(reveal);
        await f.release(0);
        fireEvent.click(await screen.findByRole("button", { name: "Hide Sample A" }));
        expect(screen.queryByText("placeholder A")).toBeNull();
        await f.release(1);
        expect(screen.queryByText("placeholder A")).toBeNull();
        expect(f.writeText).not.toHaveBeenCalled();
      } finally { f.restore(); }
    });
  }

  it("aborts and ignores late Reveal responses and errors after unmount", async () => {
    const f = prepareOrdering();
    try {
      fireEvent.click(await screen.findByRole("button", { name: "Reveal Sample A" }));
      fireEvent.click(screen.getByRole("button", { name: "Reveal Sample B" }));
      expect(f.pending[0]?.signal?.aborted).toBe(false);
      expect(f.pending[1]?.signal?.aborted).toBe(false);
      f.unmount();
      expect(f.pending[0]?.signal?.aborted).toBe(true);
      expect(f.pending[1]?.signal?.aborted).toBe(true);
      await f.release(0);
      await f.fail(1, new Error("late failure"));
      expect(screen.queryByText("placeholder A")).toBeNull();
      expect(screen.queryByText("Something went wrong.")).toBeNull();
      expect(f.writeText).not.toHaveBeenCalled();
    } finally { f.restore(); }
  });

  it("ignores a stale pre-edit or pre-delete Reveal resolving or failing late", async () => {
    const f = prepareOrdering();
    try {
      vi.spyOn(api, "updateVaultItem").mockResolvedValue({
        id: "A", name: "Sample A", category: "contact_info", masked_preview: "hidden",
        created_at: "2026-01-01", updated_at: "2026-01-02",
      });
      vi.spyOn(api, "deleteVaultItem").mockResolvedValue(undefined);
      fireEvent.click(await screen.findByRole("button", { name: "Reveal Sample A" }));
      expect(f.pending).toHaveLength(1);
      fireEvent.click(screen.getByRole("button", { name: "Edit Sample A" }));
      const dialog = await screen.findByRole("dialog", { name: "Edit Sample A" });
      fireEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(f.pending[0]?.signal?.aborted).toBe(true);

      fireEvent.click(screen.getByRole("button", { name: "Reveal Sample A" }));
      expect(f.pending).toHaveLength(2);
      await f.release(0, "stale old secret");
      expect(screen.queryByText("stale old secret")).toBeNull();
      await f.release(1, "fresh new secret");
      expect(screen.getByText("fresh new secret")).toBeVisible();

      fireEvent.click(screen.getByRole("button", { name: "Reveal Sample B" }));
      fireEvent.click(screen.getByRole("button", { name: "Delete Sample B" }));
      const confirm = await screen.findByRole("dialog", { name: "Delete Sample B?" });
      fireEvent.click(within(confirm).getByRole("button", { name: "Delete" }));
      await waitFor(() => expect(screen.queryByText("Sample B")).toBeNull());
      await f.fail(2, new Error("late delete reveal error"));
      expect(screen.queryByText("Something went wrong.")).toBeNull();
    } finally { f.restore(); }
  });

  it("clears the auto-hide timer on Hide so an older reveal never hides a newer reveal early", async () => {
    const f = prepareOrdering();
    try {
      await screen.findByRole("button", { name: "Reveal Sample A" });
      vi.useFakeTimers();
      fireEvent.click(screen.getByRole("button", { name: "Reveal Sample A" }));
      await f.release(0, "secret A1");
      expect(screen.getByText("secret A1")).toBeVisible();

      await act(async () => { vi.advanceTimersByTime(10_000); });
      fireEvent.click(screen.getByRole("button", { name: "Hide Sample A" }));
      expect(screen.queryByText("secret A1")).toBeNull();

      fireEvent.click(screen.getByRole("button", { name: "Reveal Sample A" }));
      await f.release(1, "secret A2");
      expect(screen.getByText("secret A2")).toBeVisible();

      await act(async () => { vi.advanceTimersByTime(6_000); });
      expect(screen.getByText("secret A2")).toBeVisible();

      await act(async () => { vi.advanceTimersByTime(9_500); });
      expect(screen.queryByText("secret A2")).toBeNull();
    } finally {
      vi.useRealTimers();
      f.restore();
    }
  });

  for (const sequence of ["ordered", "late", "unmount"] as const) {
    it(`respects the latest Copy action, ${sequence}`, async () => {
      const f = prepareOrdering();
      try {
        fireEvent.click(await screen.findByRole("button", { name: "Copy Sample A" }));
        if (sequence === "unmount") {
          f.unmount();
          expect(f.pending[0]?.signal?.aborted).toBe(true);
          await f.release(0);
          expect(f.writeText).not.toHaveBeenCalled();
          return;
        }
        if (sequence === "ordered") await f.release(0);
        fireEvent.click(screen.getByRole("button", { name: "Copy Sample B" }));
        if (sequence === "late") expect(f.pending[0]?.signal?.aborted).toBe(true);
        await f.release(1);
        if (sequence === "late") await f.release(0);
        expect(f.writeText).toHaveBeenLastCalledWith("placeholder B");
        if (sequence === "late") expect(f.writeText).not.toHaveBeenCalledWith("placeholder A");
        expect(screen.getByRole("button", { name: "Copy Sample B" })).toHaveTextContent("Copied");
      } finally { f.restore(); }
    });
  }

  it("ignores late Copy errors and slow clipboard writes from superseded Copy requests", async () => {
    const f = prepareOrdering();
    try {
      let rejectFirstWrite!: (err: unknown) => void;
      f.writeText
        .mockImplementationOnce(() => new Promise<void>((_, reject) => { rejectFirstWrite = reject; }))
        .mockResolvedValue(undefined);

      fireEvent.click(await screen.findByRole("button", { name: "Copy Sample A" }));
      await f.release(0);
      fireEvent.click(screen.getByRole("button", { name: "Copy Sample B" }));
      await f.release(1);
      await act(async () => { rejectFirstWrite(new Error("late write failure")); });
      expect(screen.getByRole("button", { name: "Copy Sample B" })).toHaveTextContent("Copied");
      expect(screen.getByRole("button", { name: "Copy Sample A" })).toHaveTextContent("Copy");
      expect(screen.queryByText("Something went wrong.")).toBeNull();

      fireEvent.click(screen.getByRole("button", { name: "Copy Sample A" }));
      fireEvent.click(screen.getByRole("button", { name: "Copy Sample B" }));
      await f.release(3);
      await f.fail(2, new DOMException("Aborted", "AbortError"));
      expect(screen.getByRole("button", { name: "Copy Sample B" })).toHaveTextContent("Copied");
      expect(screen.queryByText("Something went wrong.")).toBeNull();

      fireEvent.click(screen.getByRole("button", { name: "Copy Sample A" }));
      fireEvent.click(screen.getByRole("button", { name: "Copy Sample B" }));
      await f.release(5);
      await f.fail(4, new Error("late copy fetch failure"));
      expect(screen.getByRole("button", { name: "Copy Sample B" })).toHaveTextContent("Copied");
      expect(screen.queryByText("Something went wrong.")).toBeNull();
    } finally { f.restore(); }
  });

  it("cancels a pending Copy when the item is edited or deleted", async () => {
    const f = prepareOrdering();
    try {
      vi.spyOn(api, "updateVaultItem").mockResolvedValue({
        id: "A", name: "Sample A", category: "contact_info", masked_preview: "hidden",
        created_at: "2026-01-01", updated_at: "2026-01-02",
      });
      vi.spyOn(api, "deleteVaultItem").mockResolvedValue(undefined);

      fireEvent.click(await screen.findByRole("button", { name: "Copy Sample A" }));
      fireEvent.click(screen.getByRole("button", { name: "Edit Sample A" }));
      const dialog = await screen.findByRole("dialog", { name: "Edit Sample A" });
      fireEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(f.pending[0]?.signal?.aborted).toBe(true);
      await f.release(0);
      expect(f.writeText).not.toHaveBeenCalled();

      fireEvent.click(screen.getByRole("button", { name: "Copy Sample B" }));
      fireEvent.click(screen.getByRole("button", { name: "Delete Sample B" }));
      const confirm = await screen.findByRole("dialog", { name: "Delete Sample B?" });
      fireEvent.click(within(confirm).getByRole("button", { name: "Delete" }));
      await waitFor(() => expect(screen.queryByText("Sample B")).toBeNull());
      expect(f.pending[1]?.signal?.aborted).toBe(true);
      await f.release(1);
      expect(f.writeText).not.toHaveBeenCalled();
    } finally { f.restore(); }
  });

  it("keeps a newer Copy badge visible past an earlier Copy's 2s reset timer", async () => {
    const f = prepareOrdering();
    try {
      await screen.findByRole("button", { name: "Copy Sample A" });
      vi.useFakeTimers();
      fireEvent.click(screen.getByRole("button", { name: "Copy Sample A" }));
      await f.release(0);
      expect(screen.getByRole("button", { name: "Copy Sample A" })).toHaveTextContent("Copied");

      await act(async () => { vi.advanceTimersByTime(1_500); });
      fireEvent.click(screen.getByRole("button", { name: "Copy Sample B" }));
      await f.release(1);
      expect(screen.getByRole("button", { name: "Copy Sample B" })).toHaveTextContent("Copied");
      expect(screen.getByRole("button", { name: "Copy Sample A" })).toHaveTextContent("Copy");

      await act(async () => { vi.advanceTimersByTime(1_000); });
      expect(screen.getByRole("button", { name: "Copy Sample B" })).toHaveTextContent("Copied");

      await act(async () => { vi.advanceTimersByTime(1_100); });
      expect(screen.getByRole("button", { name: "Copy Sample B" })).toHaveTextContent("Copy");
    } finally {
      vi.useRealTimers();
      f.restore();
    }
  });
});
