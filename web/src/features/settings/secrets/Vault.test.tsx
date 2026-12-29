import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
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
