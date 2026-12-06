import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { RedactionLedgerEntry } from "../../../generated/RedactionLedgerEntry";
import { installMockFetch } from "../../../test-support";
import { useUi } from "../../../product/state/ui";
import { ActivityPanel } from "./ActivityPanel";
import { RedactionLedger } from "./RedactionLedger";

// Build synthetic canary tokens from parts so no literal resembles a credential.
const canary = (...parts: string[]) => parts.join("");

const entry = (over: Partial<RedactionLedgerEntry>): RedactionLedgerEntry => ({
  id: "crew:1",
  at: "2026-11-08T14:02:00Z",
  source: "crew",
  thread_id: "t-ledger",
  task_id: "task-1",
  summary: "Command npm run deploy AWS_SECRET_ACCESS_KEY=••••••••",
  category: "N2",
  hidden_count: 1,
  ...over,
});

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  useUi.setState({ timestampFormat: "24-hour" });
});

describe("redact-ledger", () => {
  it("shows the non-interactive On, locked badge and empty message when no entries exist", async () => {
    render(<RedactionLedger />);
    expect(await screen.findByText("No redaction ledger entries yet")).toBeVisible();
    const badge = screen.getByText("On, locked");
    expect(badge).toBeVisible();
    expect(badge.closest("button")).toBeNull();
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByText(/Reveal/i)).toBeNull();
  });

  it("renders populated entries with masked summaries, categories, timestamps and muted hidden counts without raw secrets or reveal controls", async () => {
    const rawSecret = canary("sk-", "canarySecretValue99887766");
    mock.secrets.seedLedger([
      entry({
        id: "crew:1",
        at: "2026-11-08T14:02:00Z",
        source: "crew",
        thread_id: "t-ledger",
        summary: "Command npm run deploy AWS_SECRET_ACCESS_KEY=••••••••",
        category: "N2",
        hidden_count: 1,
      }),
      entry({
        id: "crew:2",
        at: "2026-11-08T14:05:00Z",
        source: "crew",
        thread_id: "t-ledger",
        summary: "Read auth/redirect.ts",
        category: "allowed",
        hidden_count: 0,
      }),
      entry({
        id: "audit:3",
        at: "2026-11-08T14:09:00Z",
        source: "settings",
        thread_id: null,
        task_id: null,
        summary: "orbyn-engineering-app redaction turned off",
        category: "redaction.project",
        hidden_count: 0,
      }),
    ]);

    const { container } = render(<RedactionLedger />);
    const list = await screen.findByRole("list", { name: "Redaction ledger entries" });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(3);

    expect(screen.getByText("On, locked")).toBeVisible();
    expect(items[0]).toHaveTextContent("Crew");
    expect(items[0]).toHaveTextContent("N2");
    expect(items[0]).toHaveTextContent("••••••••");
    expect(items[0]).toHaveTextContent("1 value hidden");
    expect(items[1]).toHaveTextContent("Nothing hidden");
    expect(items[2]).toHaveTextContent("Settings");
    expect(items[2]).toHaveTextContent("redaction.project");

    expect(container.textContent).not.toContain(rawSecret);
    expect(screen.queryByRole("button", { name: /Reveal/i })).toBeNull();
    expect(screen.queryByText(/Reveal/i)).toBeNull();
  });

  it("shows Crew ledger entries inside the thread Activity tab when populated", async () => {
    mock.secrets.seedLedger([
      entry({
        id: "crew:10",
        thread_id: "t-ledger",
        summary: "Command curl -H Authorization: ••••••••",
        category: "N3",
        hidden_count: 2,
      }),
      entry({
        id: "crew:11",
        thread_id: "t-other",
        summary: "Other thread entry",
        hidden_count: 1,
      }),
    ]);

    render(<ActivityPanel threadId="t-ledger" />);
    expect(await screen.findByText("Crew ledger")).toBeVisible();
    expect(screen.getByText("On, locked")).toBeVisible();
    expect(screen.getByText("2 values hidden")).toBeVisible();
    expect(screen.queryByText("Other thread entry")).toBeNull();
  });

  it("shows error state and retries when loading the ledger fails", async () => {
    const user = userEvent.setup();
    mock.secrets.seedLedger([entry({ id: "crew:20", hidden_count: 2 })]);
    mock.fail("/api/settings/secrets/ledger", 1, 500, "internal", "Ledger store unavailable.");

    render(<RedactionLedger />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Can’t read redaction ledger");
    expect(alert).toHaveTextContent("Ledger store unavailable.");

    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("2 values hidden")).toBeVisible();
  });
});
