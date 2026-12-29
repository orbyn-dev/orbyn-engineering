import type { ResolvedForgeIdentity } from "../../../../generated/ResolvedForgeIdentity";

export const readyIdentity: ResolvedForgeIdentity = {
  provider: "github",
  host: "github.com",
  repository: "team/app",
  account: "ada",
  rule_scope: "repository",
  rule_target: "team/app",
  rule_label: "Repository rule",
  status: "ready",
  available_accounts: ["ada"],
  problem: null,
  origin_id: "origin-1",
};
