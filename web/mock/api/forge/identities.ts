import type { ForgeHostAccount } from "../../../src/generated/ForgeHostAccount";
import type { ForgeIdentityRule } from "../../../src/generated/ForgeIdentityRule";
import type { ResolvedForgeIdentity } from "../../../src/generated/ResolvedForgeIdentity";
import type { SetProjectForgeIdentity } from "../../../src/generated/SetProjectForgeIdentity";
import type { UpsertForgeIdentityRule } from "../../../src/generated/UpsertForgeIdentityRule";
import type { MockContext } from "../state.ts";
import { err, type MockResponse } from "../types.ts";

interface ForgeIdentityState {
  rules: ForgeIdentityRule[];
  nextId: number;
}

const states = new WeakMap<MockContext, ForgeIdentityState>();

function stateFor(ctx: MockContext): ForgeIdentityState {
  let state = states.get(ctx);
  if (!state) {
    const now = ctx.now();
    state = {
      nextId: 5,
      rules: [
        { id: "fi-host-gh", provider: "github", host: "github.com", scope: "host_default", target: "*", account: "blue", updated_at: now },
        { id: "fi-org-team", provider: "github", host: "github.com", scope: "owner", target: "team", account: "blue", updated_at: now },
        { id: "fi-repo-a", provider: "github", host: "github.com", scope: "repository", target: "team/a", account: "red", origin_id: "origin-team-a", updated_at: now },
      ],
    };
    states.set(ctx, state);
  }
  return state;
}

export function mockHostAccounts(ctx: MockContext): ForgeHostAccount[] {
  if (ctx.scenario === "pulls-signed-out") return [];
  return [
    { host: "github.com", account: "you", active: true, available: true },
    { host: "github.com", account: "blue", active: false, available: true },
    { host: "github.com", account: "red", active: false, available: true },
  ];
}

export function mockForgesResponse(ctx: MockContext): MockResponse {
  const off = (ctx.preferenceValues.disabled_source_control_hosts ?? []) as string[];
  const enabled = !off.includes("github");
  if (ctx.scenario === "pulls-signed-out") {
    return {
      status: 200,
      body: [{ id: "github", name: "GitHub", program: "gh", installed: true, version: "2.60.0", signed_in: false, enabled, accounts: [], host_accounts: [], problem: null }],
    };
  }
  const hostAccounts = mockHostAccounts(ctx);
  return {
    status: 200,
    body: [
      {
        id: "github",
        name: "GitHub",
        program: "gh",
        installed: true,
        version: "2.60.0",
        signed_in: true,
        enabled,
        accounts: hostAccounts.map((entry) => entry.account),
        host_accounts: hostAccounts,
        viewer: "you",
        problem: null,
      },
    ],
  };
}

function repoSlugFor(ctx: MockContext, projectId: string, repoId: string | null): { host: string; repository: string; originId: string } {
  const project = ctx.projects.find((entry) => entry.id === projectId);
  const name = (repoId && repoId !== projectId ? repoId : project?.name ?? projectId).toLowerCase().replace(/[^a-z0-9._-]+/g, "-");
  return { host: "github.com", repository: `team/${name || "a"}`, originId: `origin-${projectId}-${repoId ?? "primary"}` };
}

function resolveProjectIdentity(ctx: MockContext, projectId: string, repoId: string | null): ResolvedForgeIdentity {
  const state = stateFor(ctx);
  const { host, repository, originId } = repoSlugFor(ctx, projectId, repoId);
  const owner = repository.split("/")[0] ?? "";
  const hostAccounts = mockHostAccounts(ctx).filter((entry) => entry.host === host);
  const availableAccounts = hostAccounts.filter((entry) => entry.available).map((entry) => entry.account);

  const repoRule = state.rules.find((r) => r.provider === "github" && r.host === host && r.scope === "repository" && r.target.toLowerCase() === repository.toLowerCase());
  const ownerRule = state.rules.find((r) => r.provider === "github" && r.host === host && r.scope === "owner" && r.target.toLowerCase() === owner.toLowerCase());
  const hostRule = state.rules.find((r) => r.provider === "github" && r.host === host && r.scope === "host_default");
  const matched = repoRule ?? ownerRule ?? hostRule ?? null;

  if (!matched) {
    return {
      provider: "github",
      host,
      repository,
      account: null,
      rule_scope: null,
      rule_target: null,
      rule_label: "no rule matched",
      status: "missing_mapping",
      available_accounts: availableAccounts,
      problem: `No account rule matches ${host}/${repository}. Choose a host default or repository override.`,
      origin_id: originId,
    };
  }

  const label = matched.scope === "repository" ? "repository rule" : matched.scope === "owner" ? "owner rule" : "host default";
  const accountRecord = hostAccounts.find((entry) => entry.account === matched.account);
  const available = Boolean(accountRecord?.available);
  return {
    provider: "github",
    host,
    repository,
    account: available ? matched.account : null,
    rule_scope: matched.scope,
    rule_target: matched.target,
    rule_label: label,
    status: available ? "ready" : "account_unavailable",
    available_accounts: availableAccounts,
    problem: available ? null : `Pinned account @${matched.account} is unavailable (logged out or revoked).`,
    origin_id: originId,
  };
}

export function handleForgeIdentitySettings(
  ctx: MockContext,
  method: string,
  seg: string[],
  data: Record<string, unknown>,
): MockResponse | null {
  if (seg[2] !== "forge-identities") return null;
  const state = stateFor(ctx);
  if (method === "GET" && seg.length === 3) {
    return { status: 200, body: structuredClone(state.rules) };
  }
  if (method === "PUT" && seg.length === 3) {
    const input = data as unknown as UpsertForgeIdentityRule;
    const host = (input.host ?? "").trim().toLowerCase();
    const target = input.scope === "host_default" ? "*" : (input.target ?? "").trim();
    const account = (input.account ?? "").trim();
    if (!host || !target || !account) return err(400, "invalid_input", "Host, target, and account are required.");
    const existing = state.rules.find(
      (rule) => rule.provider === input.provider && rule.host === host && rule.scope === input.scope && rule.target.toLowerCase() === target.toLowerCase(),
    );
    if (existing) {
      existing.account = account;
      existing.updated_at = ctx.now();
      return { status: 200, body: structuredClone(existing) };
    }
    const created: ForgeIdentityRule = {
      id: `fi-${state.nextId++}`,
      provider: input.provider ?? "github",
      host,
      scope: input.scope,
      target,
      account,
      ...(input.origin_id ? { origin_id: input.origin_id } : {}),
      updated_at: ctx.now(),
    };
    state.rules.push(created);
    return { status: 200, body: structuredClone(created) };
  }
  if (method === "DELETE" && seg.length === 4 && seg[3]) {
    const idx = state.rules.findIndex((rule) => rule.id === seg[3]);
    if (idx === -1) return err(404, "not_found", "Forge identity rule not found.");
    state.rules.splice(idx, 1);
    return { status: 204 };
  }
  return null;
}

export function handleProjectForgeIdentity(
  ctx: MockContext,
  method: string,
  projectId: string,
  repoId: string | null,
  data: Record<string, unknown>,
): MockResponse {
  const project = ctx.projects.find((entry) => entry.id === projectId);
  if (!project) return err(404, "not_found", "Project not found.");
  if (!project.is_git || project.scratch) {
    return err(400, "no_remote", "This repository has no origin remote.");
  }
  if (method === "GET") {
    return { status: 200, body: resolveProjectIdentity(ctx, projectId, repoId) };
  }
  const input = data as unknown as SetProjectForgeIdentity;
  const state = stateFor(ctx);
  const { host, repository, originId } = repoSlugFor(ctx, projectId, repoId);
  if (input.origin_id && input.origin_id !== originId) {
    return err(409, "settings_conflict", "The remote origin changed. Reload and try again.");
  }
  const idx = state.rules.findIndex(
    (rule) => rule.provider === "github" && rule.host === host && rule.scope === "repository" && rule.target.toLowerCase() === repository.toLowerCase(),
  );
  const account = input.account?.trim() || null;
  if (!account) {
    if (idx >= 0) state.rules.splice(idx, 1);
  } else if (idx >= 0) {
    state.rules[idx]!.account = account;
    state.rules[idx]!.updated_at = ctx.now();
  } else {
    state.rules.push({
      id: `fi-${state.nextId++}`,
      provider: "github",
      host,
      scope: "repository",
      target: repository,
      account,
      origin_id: originId,
      updated_at: ctx.now(),
    });
  }
  return { status: 200, body: resolveProjectIdentity(ctx, projectId, repoId) };
}
