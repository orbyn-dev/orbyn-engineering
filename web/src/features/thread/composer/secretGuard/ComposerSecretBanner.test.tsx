import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Run, Thread } from "../../../../api/types";
import { engines as mockEngines } from "../../../../../mock/fixtures";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { Composer } from "../Composer";
import { installComposerTransport, type ComposerTransport } from "../support/composerTransport";
import { ComposerSecretBanner } from "./ComposerSecretBanner";
import { scanComposerSecrets } from "./composerSecretScan";

// Synthetic test credentials only — never real secrets.
const SYNTHETIC_ANTHROPIC = `sk-ant-api03-testfake${"0".repeat(16)}4f2a`;
const SYNTHETIC_SLACK = ["xoxb", "1234567890", "123456789012", "fakeTokenValue99ab"].join("-");
const SYNTHETIC_JWT =
  "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkZha2UifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
const SYNTHETIC_AWS = "AKIAIOSFODNN7EXAMPLE";
const SYNTHETIC_GOOGLE = `AIza${"G".repeat(31)}5c6d`;
const SYNTHETIC_GITHUB = `ghp_${"A".repeat(22)}7d3e`;

const baseThread: Thread = {
  id: "t-secret-guard",
  project_id: "p-app",
  title: "Atlas",
  engine: "claude",
  model: "opus",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const baseEngine: EngineStatus = {
  ...mockEngines[0]!,
  capabilities: { ...mockEngines[0]!.capabilities, steer: true },
};

describe("ComposerSecretBanner (#4580)", () => {
  it("renders nothing when findings are empty", () => {
    const { container } = render(
      <ComposerSecretBanner findings={[]} onVaultAll={vi.fn()} onDismiss={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("shows count, secret kinds, redacted previews, overflow pill, and wires actions", async () => {
    const user = userEvent.setup();
    const onVaultAll = vi.fn();
    const onDismiss = vi.fn();
    const text = [
      SYNTHETIC_ANTHROPIC,
      SYNTHETIC_SLACK,
      SYNTHETIC_AWS,
      SYNTHETIC_GOOGLE,
      SYNTHETIC_GITHUB,
    ].join(" ");
    const findings = scanComposerSecrets(text);

    render(
      <ComposerSecretBanner findings={findings} onVaultAll={onVaultAll} onDismiss={onDismiss} />,
    );

    const banner = screen.getByRole("region", { name: "Inline secret detection" });
    const status = within(banner).getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveTextContent("5 secrets detected in draft");
    expect(banner).toHaveTextContent("Anthropic API key");
    expect(banner).toHaveTextContent("sk-ant-…4f2a");
    expect(banner).toHaveTextContent("+1 more");

    // Raw secret values must never appear anywhere in banner text or attributes.
    expect(banner.innerHTML).not.toContain(SYNTHETIC_ANTHROPIC);
    expect(banner.innerHTML).not.toContain(SYNTHETIC_SLACK);
    expect(banner.innerHTML).not.toContain(SYNTHETIC_AWS);
    expect(banner.innerHTML).not.toContain(SYNTHETIC_GOOGLE);
    expect(banner.innerHTML).not.toContain(SYNTHETIC_GITHUB);

    await user.click(within(banner).getByRole("button", { name: "Mask / Vault all" }));
    expect(onVaultAll).toHaveBeenCalledTimes(1);

    await user.click(within(banner).getByRole("button", { name: "Dismiss" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });
});

describe("Composer inline secret detection & vaulting integration (#4580)", () => {
  let transport: ComposerTransport;

  beforeEach(() => {
    localStorage.clear();
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useModelStore.setState(useModelStore.getInitialState(), true);
    useUi.setState({ drafts: {}, followUpBehavior: "queue", sendShortcut: "enter" });
    useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
    transport = installComposerTransport({
      threads: { [baseThread.id]: baseThread },
      run: { id: "r-secret" } as Run,
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.clear();
  });

  it("detects secrets in typed draft, masks/vaults all into safe placeholders, and sends only vaulted text", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={baseEngine} showContext />);

    const field = screen.getByRole<HTMLTextAreaElement>("textbox");
    fireEvent.change(field, {
      target: {
        value: `Check ${SYNTHETIC_ANTHROPIC} and Bearer ${SYNTHETIC_JWT}`,
        selectionStart: 0,
      },
    });

    const banner = await screen.findByRole("region", { name: "Inline secret detection" });
    expect(banner).toHaveTextContent("2 secrets detected in draft");
    expect(banner).toHaveTextContent("Anthropic API key");
    expect(banner).toHaveTextContent("sk-ant-…4f2a");
    expect(banner).toHaveTextContent("Bearer JWT");
    expect(banner.innerHTML).not.toContain(SYNTHETIC_ANTHROPIC);
    expect(banner.innerHTML).not.toContain(SYNTHETIC_JWT);

    await user.click(within(banner).getByRole("button", { name: "Mask / Vault all" }));

    expect(screen.queryByRole("region", { name: "Inline secret detection" })).not.toBeInTheDocument();
    expect(field).toHaveValue(
      "Check {{secret:anthropic_key_1}} and Bearer {{secret:bearer_jwt_1}}",
    );

    await user.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/runs`)).toHaveLength(1);
    });
    const sentRun = transport.lastRequest("POST", `/api/threads/${baseThread.id}/runs`);
    const sentPrompt = (sentRun?.body as { prompt?: string } | undefined)?.prompt ?? "";
    expect(sentPrompt).toBe(
      "Check {{secret:anthropic_key_1}} and Bearer {{secret:bearer_jwt_1}}",
    );
    expect(sentPrompt).not.toContain(SYNTHETIC_ANTHROPIC);
    expect(sentPrompt).not.toContain(SYNTHETIC_JWT);
  });

  it("lets the user dismiss a false positive while keeping text, and re-arms on a new secret", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={baseEngine} showContext />);

    const field = screen.getByRole<HTMLTextAreaElement>("textbox");
    const initialDraft = `Slack token ${SYNTHETIC_SLACK}`;
    fireEvent.change(field, {
      target: { value: initialDraft, selectionStart: initialDraft.length },
    });

    const banner = await screen.findByRole("region", { name: "Inline secret detection" });
    await user.click(within(banner).getByRole("button", { name: "Dismiss" }));

    expect(screen.queryByRole("region", { name: "Inline secret detection" })).not.toBeInTheDocument();
    expect(field).toHaveValue(initialDraft);
    expect(field).toHaveFocus();

    // Adding ordinary prose after dismissal does not re-open the banner.
    const withProse = `${initialDraft} please inspect`;
    fireEvent.change(field, {
      target: { value: withProse, selectionStart: withProse.length },
    });
    expect(screen.queryByRole("region", { name: "Inline secret detection" })).not.toBeInTheDocument();

    // Adding a second distinct secret re-arms the banner for the new secret.
    const withSecondSecret = `${withProse} ${SYNTHETIC_AWS}`;
    fireEvent.change(field, {
      target: { value: withSecondSecret, selectionStart: withSecondSecret.length },
    });
    const reopened = await screen.findByRole("region", { name: "Inline secret detection" });
    expect(reopened).toHaveTextContent("1 secret detected in draft");
    expect(reopened).toHaveTextContent("AWS access key");

    // Mask / Vault all must vault only the visible non-dismissed secret, preserving the dismissed one.
    await user.click(within(reopened).getByRole("button", { name: "Mask / Vault all" }));
    expect(screen.queryByRole("region", { name: "Inline secret detection" })).not.toBeInTheDocument();
    expect(field).toHaveValue(`${withProse} {{secret:aws_access_key_1}}`);
    expect(field).toHaveFocus();
  });

  it("does not double-prompt after PasteKeyReview Keep as text", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={baseEngine} showContext />);

    const field = screen.getByRole<HTMLTextAreaElement>("textbox");
    fireEvent.paste(field, {
      clipboardData: {
        getData: (type: string) => (type === "text/plain" ? `Keep ${SYNTHETIC_ANTHROPIC}` : ""),
        files: [],
        items: [],
      },
    });

    const pasteReview = await screen.findByRole("region", { name: "API key paste review" });
    await user.click(within(pasteReview).getByRole("button", { name: /^Keep as text/ }));

    expect(field).toHaveValue(`Keep ${SYNTHETIC_ANTHROPIC}`);
    expect(screen.queryByRole("region", { name: "Inline secret detection" })).not.toBeInTheDocument();
  });

  it("still flags unreviewed secrets (e.g. Slack token) in a mixed paste after PasteKeyReview resolves", async () => {
    const user = userEvent.setup();
    render(<Composer thread={baseThread} engine={baseEngine} showContext />);

    const field = screen.getByRole<HTMLTextAreaElement>("textbox");
    const mixedPaste = `Keys ${SYNTHETIC_ANTHROPIC} and ${SYNTHETIC_SLACK}`;
    fireEvent.paste(field, {
      clipboardData: {
        getData: (type: string) => (type === "text/plain" ? mixedPaste : ""),
        files: [],
        items: [],
      },
    });

    const pasteReview = await screen.findByRole("region", { name: "API key paste review" });
    await user.click(within(pasteReview).getByRole("button", { name: /^Keep as text/ }));

    expect(field).toHaveValue(mixedPaste);
    const banner = await screen.findByRole("region", { name: "Inline secret detection" });
    expect(banner).toHaveTextContent("1 secret detected in draft");
    expect(banner).toHaveTextContent("Slack token");
    expect(banner).not.toHaveTextContent("Anthropic API key");
  });
});
