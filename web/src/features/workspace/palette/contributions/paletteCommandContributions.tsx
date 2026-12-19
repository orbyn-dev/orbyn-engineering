import { Activity, BarChart3, BookOpen, Brain, CircleDot, Clock, FileSearch, GitPullRequest, Inbox, Puzzle, ShieldAlert, ShieldCheck, SlidersHorizontal, Users } from "lucide-react";
import type { ReactNode } from "react";
import { orderContributions, resolveContributionSurfaceMode, validateContributionEntries, type ContributionEntry } from "../../../../product/contributions/registry";
import type { Route } from "../../../../product/state/route";

export interface PaletteCommandEntry {
  key: string;
  group: "Commands" | "Crew";
  label: string;
  meta?: string;
  search?: string;
  icon: ReactNode;
  route: Route;
}

export interface PaletteCommandContext {
  crewPreview: boolean;
}

export interface PaletteCommandContribution extends ContributionEntry<PaletteCommandContext> {
  entry: PaletteCommandEntry;
}

const cmd = (id: string, order: number, entry: PaletteCommandEntry, when?: (ctx: PaletteCommandContext) => boolean): PaletteCommandContribution => ({
  id, order, ...(when ? { when } : {}), entry, render: () => entry.icon,
});
const crewOnly = ({ crewPreview }: PaletteCommandContext) => crewPreview;

export const PALETTE_COMMAND_CONTRIBUTIONS: readonly PaletteCommandContribution[] = orderContributions(
  validateContributionEntries([
    cmd("cmd.plugins", 10, { key: "plugins", group: "Commands", label: "Plugins", meta: "Streaming Voice, Computer Use, MCP and connectors", search: "plugins voice computer use mcp connectors", icon: <Puzzle size={16} aria-hidden />, route: { name: "plugins" } }),
    cmd("cmd.usage", 20, { key: "usage", group: "Commands", label: "Usage", meta: "Tokens, cost, limits and account billing", search: "usage tokens cost limits quota billing", icon: <BarChart3 size={16} aria-hidden />, route: { name: "usage" } }),
    cmd("cmd.tasks", 30, { key: "tasks", group: "Commands", label: "Scheduled tasks", meta: "Recurring schedules and task runs", search: "scheduled tasks cron automation jobs", icon: <Clock size={16} aria-hidden />, route: { name: "tasks" } }),
    cmd("cmd.skills", 40, { key: "skills", group: "Commands", label: "Skills", meta: "Built-in and lesson skills", search: "skills library commands", icon: <BookOpen size={16} aria-hidden />, route: { name: "skills" } }),
    cmd("cmd.memory", 50, { key: "memory", group: "Commands", label: "Memory", meta: "Saved notes and project context", search: "memory notes saved context", icon: <Brain size={16} aria-hidden />, route: { name: "memory" } }),
    cmd("cmd.reviews", 60, { key: "reviews", group: "Commands", label: "Reviews", meta: "Pull requests and code reviews", search: "reviews pull requests prs", icon: <GitPullRequest size={16} aria-hidden />, route: { name: "pulls" } }),
    cmd("cmd.issues", 70, { key: "issues", group: "Commands", label: "Issues", meta: "Connected tracker issues", search: "issues tracker tickets", icon: <CircleDot size={16} aria-hidden />, route: { name: "issues" } }),
    cmd("cmd.gate", 80, { key: "gate", group: "Commands", label: "Review gate", meta: "Merge gate checks and decisions", search: "review gate merge checks", icon: <ShieldCheck size={16} aria-hidden />, route: { name: "gate" } }),
    cmd("cmd.inspect", 85, { key: "inspect", group: "Commands", label: "Inspect", meta: "Local build metadata inspector", search: "inspect artifact build metadata local file", icon: <FileSearch size={16} aria-hidden />, route: { name: "inspect" } }),
    cmd("cmd.security-review", 90, { key: "security-review", group: "Commands", label: "Security review", meta: "Security findings and reports", search: "security review findings audit", icon: <ShieldAlert size={16} aria-hidden />, route: { name: "security-review" } }),
    cmd("crew.team", 100, { key: "crew:team", group: "Crew", label: "Crew · Team", meta: "Your project bot team", search: "crew bots team chief of staff builder reviewer researcher", icon: <Users size={16} aria-hidden />, route: { name: "crew", tab: "team" } }, crewOnly),
    cmd("crew.activity", 110, { key: "crew:activity", group: "Crew", label: "Crew · Activity", meta: "Active runs and delegations", search: "crew activity runs delegations", icon: <Activity size={16} aria-hidden />, route: { name: "crew", tab: "activity" } }, crewOnly),
    cmd("crew.reviewer-ledger", 120, { key: "crew:reviewer-ledger", group: "Crew", label: "Crew · Reviewer ledger", meta: "Review gate passes and blockers", search: "crew reviewer ledger review gate blockers", icon: <ShieldCheck size={16} aria-hidden />, route: { name: "crew", tab: "activity", filter: "reviewer" } }, crewOnly),
    cmd("crew.inbox", 130, { key: "crew:inbox", group: "Crew", label: "Crew · Inbox", meta: "Questions and held commands", search: "crew inbox needs you approvals", icon: <Inbox size={16} aria-hidden />, route: { name: "crew", tab: "inbox" } }, crewOnly),
    cmd("crew.setup", 140, { key: "crew:setup", group: "Crew", label: "Crew · Project setup", meta: "Configure roles with Chief of Staff", search: "crew project setup roles chief of staff", icon: <SlidersHorizontal size={16} aria-hidden />, route: { name: "crew", tab: "setup" } }, crewOnly),
  ]),
);

export function resolvePaletteCommandContributions(
  context: PaletteCommandContext,
  entries: readonly PaletteCommandContribution[] = PALETTE_COMMAND_CONTRIBUTIONS,
): { commands: PaletteCommandEntry[]; crew: PaletteCommandEntry[] } {
  const source = resolveContributionSurfaceMode() === "fallback"
    ? PALETTE_COMMAND_CONTRIBUTIONS
    : entries === PALETTE_COMMAND_CONTRIBUTIONS ? entries : orderContributions(validateContributionEntries(entries));
  const commands: PaletteCommandEntry[] = [];
  const crew: PaletteCommandEntry[] = [];
  for (const contribution of source) {
    let enabled = true;
    if (contribution.when) {
      try { enabled = contribution.when(context); } catch (error) {
        console.error(`Contribution "${contribution.id}" failed:`, error);
        enabled = false;
      }
    }
    if (enabled) (contribution.entry.group === "Crew" ? crew : commands).push(contribution.entry);
  }
  return { commands, crew };
}
