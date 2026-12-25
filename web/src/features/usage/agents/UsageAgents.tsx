import type { AgentUsage, AgentUsagePage } from "../../../api/types";
import { ErrorState } from "../../../product/ui/states";
import type { ApiFailure } from "../api";
import { UsageModelsCell, UsageTokenCacheCostCells } from "../UsageView";
import { ReadingTag, UsageDisclosure } from "../UsageParts";
import { formatCount } from "../usageReadings";

function splitList(value: string): string[] {
  return value.split(", ").map((entry) => entry.trim()).filter(Boolean);
}

function activityText(agent: AgentUsage): { steps: string; turns: string } {
  const steps = `${formatCount(agent.steps)} step${agent.steps === 1 ? "" : "s"}`;
  const turns =
    agent.turns === null || agent.threads === null
      ? "Turns/threads Unknown"
      : `${formatCount(agent.turns)} turn${agent.turns === 1 ? "" : "s"} · ${formatCount(agent.threads)} thread${agent.threads === 1 ? "" : "s"}`;
  return { steps, turns };
}

function AgentRow({ agent, nameOf }: { agent: AgentUsage; nameOf(engine: string): string }) {
  const label = agent.agent ?? "Unattributed";
  const engines = splitList(agent.engine).map(nameOf);
  const accounts = splitList(agent.account);
  const scope = agent.agent === null
    ? "No bot identity · kept separate"
    : engines.length > 0
      ? `${engines.join(" · ")}${accounts.length > 0 ? ` · ${accounts.join(", ")}` : ""}`
      : "No engine attribution";
  const notes = agent.coverage ?? [];
  const { steps, turns } = activityText(agent);
  return (
    <tr data-agent={agent.agent ?? ""} data-unattributed={agent.agent === null ? "true" : undefined} data-engine={agent.engine}>
      <td>
        <b>{label}</b>
        <small>{scope}</small>
      </td>
      <UsageTokenCacheCostCells row={agent} />
      <td>
        <b>{steps}</b>
        <small>{turns}</small>
      </td>
      <UsageModelsCell models={agent.models ?? []} />
      <td>
        {notes.length > 0 ? (
          <>
            <ReadingTag tone="unknown">Coverage</ReadingTag>
            <small title={notes.join(" ")}>{notes[0]}{notes.length > 1 ? ` +${notes.length - 1} more` : ""}</small>
          </>
        ) : (
          <span>—</span>
        )}
      </td>
    </tr>
  );
}

/**
 * By agent (usage-agents): effective local request rows grouped by Crew agent. Unattributed
 * requests stay in their own row and are never folded into a bot; rows counted under a parent,
 * local history or account billing are not added. Currencies stay separate and a real zero cost
 * stays $0.00. Local only: peer snapshots carry no bot attribution.
 */
export function UsageAgents({
  page,
  pending,
  error,
  local,
  only,
  nameOf,
  onRetry,
}: {
  page: AgentUsagePage | null;
  pending: boolean;
  error: ApiFailure | null;
  local: boolean;
  only: string | null;
  nameOf(engine: string): string;
  onRetry(): void;
}) {
  const intro = (
    <p className="usage-reading-sub">
      Effective local request rows grouped by Crew agent. Unattributed requests stay in their own row and are never folded into a bot; parent, history and account-billing overlaps are not added.
    </p>
  );
  if (!local) {
    return (
      <section className="usage-section" id="usage-agents" aria-label="By agent" data-usage-agents="true">
        <UsageDisclosure summary="By agent" meta="Local only">
          <div className="usage-callout">
            <b>Agent usage is local</b>
            <p>Agent attribution is recorded on the computer that made each request. A peer's snapshot has no bot attribution; switch the computer to This computer to read its agents.</p>
          </div>
        </UsageDisclosure>
      </section>
    );
  }
  if (!page && pending) {
    return (
      <section className="usage-section" id="usage-agents" aria-label="By agent" data-usage-agents="true">
        <UsageDisclosure summary="By agent" meta="Loading…">
          <p className="usage-reading-sub" role="status">Reading agent usage…</p>
        </UsageDisclosure>
      </section>
    );
  }
  if (!page || !Array.isArray(page.agents)) {
    return (
      <section className="usage-section" id="usage-agents" aria-label="By agent" data-usage-agents="true">
        {error ? (
          <ErrorState title="Couldn't load agent usage" failure={error} onRetry={onRetry} />
        ) : (
          <div className="usage-callout usage-callout-warn" role="alert">
            <b>Agent usage could not be read</b>
            <p>The service answered with an unexpected shape for per-agent usage. Nothing is shown as zero; reopen the page to try the read again.</p>
          </div>
        )}
      </section>
    );
  }

  const agents = page.agents.filter((agent) => !only || splitList(agent.engine).includes(only));
  const known = agents.filter((agent) => agent.agent !== null);
  const unattributed = agents.find((agent) => agent.agent === null) ?? null;
  const notes = [
    ...new Set([
      ...(page.coverage ?? []),
      ...agents.flatMap((agent) => agent.coverage ?? []),
    ]),
  ];
  const definitions = (
    <UsageDisclosure summary="How agent totals are counted">
      <p className="usage-reading-sub">By agent covers effective local request rows. Rows counted under a parent, local history, or account billing are not added; unattributed requests stay in their own row and are never folded into a bot. Currencies are never combined, and a real zero charge stays $0.00 while missing cost evidence reads Unavailable or Unpriced. Aggregated local history and stored run usage without request rows have no agent attribution.</p>
    </UsageDisclosure>
  );
  const coverageNotes = (
    notes.length > 0 ? (
      <div className="usage-callout usage-callout-warn" role="note">
        <b>Coverage notes</b>
        <ul className="usage-key-list">
          {notes.map((note) => <li key={note}>{note}</li>)}
        </ul>
      </div>
    ) : null
  );
  const meta = agents.length > 0
    ? `${known.length} agent${known.length === 1 ? "" : "s"}${unattributed ? " · + unattributed" : ""}`
    : undefined;

  return (
    <section className="usage-section" id="usage-agents" aria-label="By agent" data-usage-agents="true">
      <UsageDisclosure summary="By agent" meta={meta}>
        {intro}
        {agents.length === 0 ? (
          <>
            <p className="usage-note">No agent-attributed local request rows in this window. Unattributed requests would appear in their own row.</p>
            {coverageNotes}
            {definitions}
          </>
        ) : (
          <>
            <div className="usage-table usage-data-table">
              <table aria-label="Usage by agent">
                <thead>
                  <tr>
                    <th scope="col">Agent</th>
                    <th scope="col">Processed tokens</th>
                    <th scope="col">Cache</th>
                    <th scope="col">Cost</th>
                    <th scope="col">Activity</th>
                    <th scope="col">Models</th>
                    <th scope="col">Coverage</th>
                  </tr>
                </thead>
                <tbody>
                  {agents.map((agent) => (
                    <AgentRow key={agent.agent ?? "unattributed"} agent={agent} nameOf={nameOf} />
                  ))}
                </tbody>
              </table>
            </div>
            {coverageNotes}
            {definitions}
          </>
        )}
      </UsageDisclosure>
    </section>
  );
}