import type { EngineStatus } from "../../../api/types";
import { Button } from "../../../ui/controls";
import { buildCustomCrewRole, toWireProvider } from "./crewProfileCodec";
import { DEFAULT_CREW_MODEL, useCrewProfiles, type CrewRoleConfig, type ProjectCrewProfile } from "./crewProfileStore";

const list = new Intl.ListFormat("en", { type: "conjunction" });

export function CrewGoalSetup({
  draft, engines, disabled, onAdd, announcement,
}: {
  draft: ProjectCrewProfile;
  engines: readonly EngineStatus[] | null | undefined;
  disabled: boolean;
  onAdd: (roles: CrewRoleConfig[], announcement: string) => void;
  announcement: string;
}) {
  const enabled = draft.roles.filter((bot) => bot.enabled && bot.id.toLowerCase() !== "chief");
  const builders = enabled.filter((bot) => bot.role === "build" && bot.isolatedWorktree);
  const needsBuilder = builders.length === 0;
  const verifiers = [
    { role: "qa", name: "Codex QA" },
    { role: "review", name: "Codex Reviewer" },
  ] as const;
  const configured = verifiers.filter(({ role }) =>
    enabled.some((bot) => bot.role === role && toWireProvider(bot.provider) === "codex"),
  );
  const missing = verifiers.filter((entry) => !configured.includes(entry));
  const additions = [
    ...(needsBuilder ? ["1 Builder"] : []),
    ...missing.map(({ name }) => name),
  ];
  const codex = engines?.find((engine) => engine.id === "codex");
  const connected = codex?.installed && codex.auth === "logged_in"
    && !codex.problem && !codex.start_issue && codex.compatibility?.status !== "broken";
  const template = enabled.find((bot) => bot.role === "build");
  const unavailable = (missing.length > 0 || (needsBuilder && !template)) && !connected;
  const defaultFaceStyle = useCrewProfiles((state) => state.global.defaultFaceStyle);
  const add = () => {
    const roles: CrewRoleConfig[] = [];
    const append = (role: "build" | "qa" | "review") => {
      const source = role === "build" ? template : undefined;
      const next = buildCustomCrewRole(role, [...draft.roles, ...roles],
        source?.provider ?? "Codex", source?.model ?? DEFAULT_CREW_MODEL, source?.effort ?? "Default",
        defaultFaceStyle);
      roles.push({ ...next, isolatedWorktree: role === "build" });
    };
    if (needsBuilder) append("build");
    for (const { role } of missing) append(role);
    onAdd(roles, `Added ${list.format(roles.map((role) => role.name))}. Review the roles, then save team setup.`);
  };

  return (
    <div className="ch-goal-setup">
      <div>
        {builders.length} isolated Builder{builders.length === 1 ? "" : "s"}
        {configured.length > 0 && ` · ${list.format(configured.map(({ name }) => name))} configured`}
        {additions.length > 0 && <small>Add {list.format(additions)} for Crew goals.</small>}
        {unavailable && <small>{missing.length ? "Connect Codex to add QA and Reviewer." : "Connect Codex to add Builders."}</small>}
        {(!draft.checks.length || draft.checks.some((check) => !check.trim())) && <small>Add project checks in Workspace rules.</small>}
        {draft.workMode === "isolated" && (
          <small>Only configured bots run. Choose Parallel in Workspace rules for temporary Builders.</small>
        )}
        {draft.workMode === "parallel" && draft.maxParallelBots >= 2 && (
          <small>The lead adds temporary Builders as needed, up to {draft.maxParallelBots} bots total.</small>
        )}
        {draft.maxParallelBots < 2 && <small>Set Max parallel bots to at least 2 to run Builders together.</small>}
        <small role="status">{announcement}</small>
      </div>
      {additions.length > 0 && (
        <Button small tone="secondary" disabled={disabled || unavailable} onClick={add}>Add missing roles</Button>
      )}
    </div>
  );
}
