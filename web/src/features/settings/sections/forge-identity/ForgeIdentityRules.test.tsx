import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ForgeHostAccount } from "../../../../generated/ForgeHostAccount";
import type { ForgeIdentityRule } from "../../../../generated/ForgeIdentityRule";
import type { ForgeStatus } from "../../../../generated/ForgeStatus";
import type { ResolvedForgeIdentity } from "../../../../generated/ResolvedForgeIdentity";
import { RepositoryAccess } from "../RepositoryAccess";
import { extractGitHubHostAccounts, ForgeIdentityRules } from "./ForgeIdentityRules";

const ACCOUNTS: ForgeHostAccount[] = [
  { host: "github.com", account: "blue", active: true, available: true },
  { host: "github.com", account: "red", active: false, available: true },
];

const ACCOUNTS_RED_REVOKED: ForgeHostAccount[] = [
  { host: "github.com", account: "blue", active: true, available: true },
  { host: "github.com", account: "red", active: false, available: false },
];

function makeGitHubForge(hostAccounts?: ForgeHostAccount[]): ForgeStatus[] {
  return [
    {
      id: "github",
      name: "GitHub",
      program: "gh",
      installed: true,
      version: "2.60.0",
      signed_in: true,
      enabled: true,
      accounts: ["blue", "red"],
      ...(hostAccounts !== undefined ? { host_accounts: hostAccounts } : {}),
      viewer: "blue",
      problem: null,
    },
  ];
}

const INITIAL_RULES: ForgeIdentityRule[] = [
  { id: "r-host", provider: "github", host: "github.com", scope: "host_default", target: "*", account: "blue", updated_at: "2026-01-01T00:00:00Z" },
  { id: "r-org", provider: "github", host: "github.com", scope: "owner", target: "team", account: "blue", updated_at: "2026-01-01T00:00:00Z" },
  { id: "r-repo", provider: "github", host: "github.com", scope: "repository", target: "team/a", account: "red", updated_at: "2026-01-01T00:00:00Z" },
];

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("extractGitHubHostAccounts", () => {
  it("fails closed when host_accounts is an empty array instead of falling back to flat accounts", () => {
    expect(extractGitHubHostAccounts(makeGitHubForge([]))).toEqual([]);
  });

  it("falls back to flat accounts only when host_accounts is omitted", () => {
    expect(extractGitHubHostAccounts(makeGitHubForge(undefined)).map((a) => a.account)).toEqual(["blue", "red"]);
  });
});

describe("ForgeIdentityRules", () => {
  it("renders host default, org/owner, and repository rules with NativeSelect and zero raw <select>", async () => {
    const user = userEvent.setup();
    let rules = structuredClone(INITIAL_RULES);
    const sent: Array<{ method: string; url: string; body: unknown }> = [];
    const onRulesChanged = vi.fn();

    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;
      sent.push({ method, url, body });
      if (url === "/api/settings/forge-identities" && method === "GET") {
        return Response.json(rules);
      }
      if (url === "/api/settings/forge-identities" && method === "PUT") {
        const idx = rules.findIndex((r) => r.scope === body.scope && r.target === body.target && r.host === body.host);
        const updated: ForgeIdentityRule = {
          id: idx >= 0 ? rules[idx]!.id : "r-new",
          provider: "github",
          host: body.host,
          scope: body.scope,
          target: body.target,
          account: body.account,
          updated_at: "2026-01-02T00:00:00Z",
        };
        if (idx >= 0) rules[idx] = updated;
        else rules = [...rules, updated];
        return Response.json(updated);
      }
      if (url.startsWith("/api/settings/forge-identities/") && method === "DELETE") {
        const id = url.split("/").pop();
        rules = rules.filter((r) => r.id !== id);
        return new Response(null, { status: 204 });
      }
      return new Response("not found", { status: 404 });
    }));

    const { container } = render(
      <ForgeIdentityRules forges={makeGitHubForge(ACCOUNTS)} offline={false} onRulesChanged={onRulesChanged} />,
    );

    const region = await screen.findByRole("region", { name: "GitHub account rules" });
    expect(region).toBeVisible();
    expect(await screen.findByText("github.com/team/*")).toBeVisible();
    expect(screen.getByText("github.com/team/a")).toBeVisible();
    expect(container.querySelectorAll("select")).toHaveLength(0);

    // Switch host default from @blue to @red (uses normalized target "*")
    await user.click(screen.getByRole("button", { name: "Host default account for github.com" }));
    await user.click(screen.getByRole("option", { name: /@red/ }));
    await waitFor(() =>
      expect(sent).toContainEqual({
        method: "PUT",
        url: "/api/settings/forge-identities",
        body: { provider: "github", host: "github.com", scope: "host_default", target: "*", account: "red" },
      }),
    );
    expect(onRulesChanged).toHaveBeenCalledTimes(1);

    // Delete repository rule
    await user.click(screen.getByRole("button", { name: "Remove rule for team/a" }));
    await waitFor(() =>
      expect(sent).toContainEqual({
        method: "DELETE",
        url: "/api/settings/forge-identities/r-repo",
        body: undefined,
      }),
    );
    expect(onRulesChanged).toHaveBeenCalledTimes(2);
  });

  it("keeps the Add rule form open and preserves input when saving fails", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn(async (_url: string, init?: RequestInit) => {
      if (init?.method === "PUT") {
        return Response.json({ code: "invalid_input", message: "Invalid repository target." }, { status: 400 });
      }
      return Response.json(INITIAL_RULES);
    }));

    render(<ForgeIdentityRules forges={makeGitHubForge(ACCOUNTS)} offline={false} />);
    await screen.findByText("github.com/team/*");

    await user.click(screen.getByRole("button", { name: "Add rule" }));
    const targetInput = screen.getByPlaceholderText("team");
    await user.type(targetInput, "bad/target");
    await user.click(screen.getByRole("button", { name: "Save rule" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Invalid repository target.");
    expect(targetInput).toHaveValue("bad/target");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Add rule" })).toHaveFocus();
  });

  it("shows a blocked alert when a pinned account is unavailable or revoked", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => Response.json(INITIAL_RULES)));
    render(<ForgeIdentityRules forges={makeGitHubForge(ACCOUNTS_RED_REVOKED)} offline={false} />);

    const repoItem = await screen.findByText("github.com/team/a");
    const row = repoItem.closest("li")!;
    expect(row).toHaveAttribute("data-identity-status", "blocked");
    const alerts = within(row).getAllByRole("alert");
    expect(alerts.some((el) => el.textContent?.includes("Unavailable"))).toBe(true);
    expect(alerts.some((el) => el.textContent?.includes("@red is unavailable"))).toBe(true);
  });

  it("auto-collapses inside a disclosure when there is at most one GitHub account and zero custom rules", async () => {
    const user = userEvent.setup();
    const singleAccount: ForgeHostAccount[] = [{ host: "github.com", account: "blue", active: true, available: true }];
    vi.stubGlobal("fetch", vi.fn(async () => Response.json([])));
    render(<ForgeIdentityRules forges={makeGitHubForge(singleAccount)} offline={false} />);

    const toggle = await screen.findByRole("button", { name: "GitHub account rules" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "GitHub account rules" })).toBeNull();

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("region", { name: "GitHub account rules" })).toBeVisible();
  });

  it("moves focus to the disclosure toggle when removing the last custom rule collapses the section", async () => {
    const user = userEvent.setup();
    const singleAccount: ForgeHostAccount[] = [{ host: "github.com", account: "blue", active: true, available: true }];
    let rules: ForgeIdentityRule[] = [
      { id: "r-last", provider: "github", host: "github.com", scope: "owner", target: "team", account: "blue", updated_at: "2026-04-12T00:00:00Z" },
    ];
    vi.stubGlobal("fetch", vi.fn(async (_url: string, init?: RequestInit) => {
      if (init?.method === "DELETE") { rules = []; return new Response(null, { status: 204 }); }
      return Response.json(rules);
    }));
    render(<ForgeIdentityRules forges={makeGitHubForge(singleAccount)} offline={false} />);
    await user.click(await screen.findByRole("button", { name: "Remove rule for team" }));
    const toggle = screen.getByRole("button", { name: "GitHub account rules" });
    await waitFor(() => expect(toggle).toHaveAttribute("aria-expanded", "false"));
    expect(toggle).toHaveFocus();
  });
});

describe("RepositoryAccess identity override", () => {
  const project = { id: "p-1", name: "atlas", trusted: true, is_git: true };

  it("loads resolved identity, switches repository override with origin_id, and uses zero raw <select>", async () => {
    const user = userEvent.setup();
    const writes: unknown[] = [];
    const onRulesChanged = vi.fn();
    const initial: ResolvedForgeIdentity = {
      provider: "github",
      host: "github.com",
      repository: "team/a",
      account: "blue",
      rule_scope: "owner",
      rule_target: "team",
      rule_label: "owner rule",
      status: "ready",
      available_accounts: ["blue", "red"],
      problem: null,
      origin_id: "origin-1",
    };
    const updated: ResolvedForgeIdentity = {
      ...initial,
      account: "red",
      rule_scope: "repository",
      rule_target: "team/a",
      rule_label: "repository rule",
      origin_id: "origin-2",
    };

    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/projects/p-1/repos") return Response.json({ repositories: [project] });
      if (url === "/api/projects/p-1/forge-identity" && (!init?.method || init.method === "GET")) {
        return Response.json(initial);
      }
      if (url === "/api/projects/p-1/forge-identity" && init?.method === "PUT") {
        writes.push(JSON.parse(String(init.body)));
        return Response.json(updated);
      }
      return new Response("not found", { status: 404 });
    }));

    const { container } = render(
      <RepositoryAccess
        project={project}
        offline={false}
        scanning={false}
        forgeAccounts={ACCOUNTS}
        onRulesChanged={onRulesChanged}
      />,
    );

    expect(await screen.findByText("Ready")).toBeVisible();
    expect(container.querySelectorAll("select")).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "Repository account override for team/a" }));
    await user.click(screen.getByRole("option", { name: "@red" }));

    await waitFor(() => expect(writes).toEqual([{ account: "red", origin_id: "origin-1" }]));
    expect(onRulesChanged).toHaveBeenCalledOnce();
  });

  it("treats a revoked repository pin with account: null as pinned and lets the user clear it", async () => {
    const user = userEvent.setup();
    const writes: unknown[] = [];
    const revokedPin: ResolvedForgeIdentity = {
      provider: "github",
      host: "github.com",
      repository: "team/a",
      account: null,
      rule_scope: "repository",
      rule_target: "team/a",
      rule_label: "repository rule",
      status: "account_unavailable",
      available_accounts: ["blue"],
      problem: "Pinned account @red is unavailable (logged out or revoked).",
      origin_id: "origin-1",
    };
    const cleared: ResolvedForgeIdentity = {
      ...revokedPin,
      account: "blue",
      rule_scope: "host_default",
      rule_target: "*",
      rule_label: "host default",
      status: "ready",
      problem: null,
    };

    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      if (url === "/api/projects/p-1/repos") return Response.json({ repositories: [project] });
      if (url === "/api/projects/p-1/forge-identity" && (!init?.method || init.method === "GET")) {
        return Response.json(revokedPin);
      }
      if (url === "/api/projects/p-1/forge-identity" && init?.method === "PUT") {
        writes.push(JSON.parse(String(init.body)));
        return Response.json(cleared);
      }
      return new Response("not found", { status: 404 });
    }));

    render(<RepositoryAccess project={project} offline={false} scanning={false} forgeAccounts={ACCOUNTS_RED_REVOKED} />);

    expect(await screen.findByText("Account unavailable")).toBeVisible();
    const trigger = screen.getByRole("button", { name: "Repository account override for team/a" });
    expect(trigger).toHaveTextContent("Pinned account (unavailable)");

    await user.click(trigger);
    await user.click(screen.getByRole("option", { name: "Clear repository override (inherit)" }));
    await waitFor(() => expect(writes).toEqual([{ account: null, origin_id: "origin-1" }]));
    expect(await screen.findByText("Ready")).toBeVisible();
  });

  it.each([
    ["missing_mapping", "Missing mapping", "No rule matches this repository."],
    ["remote_changed", "Remote changed", "Remote URL changed since last check."],
  ] as const)("renders %s status pill and problem alert", async (status, expectedLabel, problem) => {
    const blocked: ResolvedForgeIdentity = {
      provider: "github",
      host: "github.com",
      repository: "team/a",
      account: null,
      rule_scope: status === "missing_mapping" ? null : "repository",
      rule_target: status === "missing_mapping" ? null : "team/a",
      rule_label: "repository rule",
      status,
      available_accounts: ["blue"],
      problem,
      origin_id: "origin-1",
    };

    vi.stubGlobal("fetch", vi.fn(async (url: string) => {
      if (url === "/api/projects/p-1/repos") return Response.json({ repositories: [project] });
      if (url === "/api/projects/p-1/forge-identity") return Response.json(blocked);
      return new Response("not found", { status: 404 });
    }));

    render(<RepositoryAccess project={project} offline={false} scanning={false} forgeAccounts={ACCOUNTS_RED_REVOKED} />);

    expect(await screen.findByText(expectedLabel)).toBeVisible();
    expect(screen.getByText(problem)).toBeVisible();
  });
});
