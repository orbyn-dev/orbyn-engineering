import { FolderGit2, ShieldOff } from "lucide-react";
import { useState } from "react";
import type { EngineStatus, PermissionMode } from "../../../api/types";
import { ACCESS, offeredModes, refusalSentence, refusedModes } from "../../../product/composer/access";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import { NativeButton } from "../../../ui/native";
import { NewThreadDialog, useRepos } from "../../repos";
import { ModelPickerTrigger, useTraitsMenu } from "../../thread";
import { useDraftCrewControls, type DraftCrewControls } from "./DraftCrewControls";
import type { ModelChoice } from "./draftHelpers";

/** The new-thread dialog's Permission control: the composer's own permission menu, with the modes the engine refuses dimmed. */
export function PermissionControl({ engine, access, onAccess }: { engine: EngineStatus; access: PermissionMode; onAccess(mode: PermissionMode): void }) {
  const refused = refusedModes(engine);
  const sentence = refusalSentence(engine.id, engine.name, refused);
  const [pressed, setPressed] = useState(false);
  const traits = useTraitsMenu({
    model: null, effort: null, extras: {}, access, modes: offeredModes(engine),
    ...(refused.length > 0 ? { refused: { modes: refused, sentence, onPick: () => setPressed(true) } } : {}),
    onEffort: () => undefined, onOption: () => undefined, onAccess,
  });
  return (
    <>
      <NativeButton size="sm" aria-haspopup="menu" aria-label={`Permissions: ${ACCESS[access].label}`} icon={(() => { const Icon = ACCESS[access].icon; return <Icon size={14} strokeWidth={1.5} aria-hidden />; })()}
        onClick={(event) => traits.openAt(event.currentTarget, true)}>
        {ACCESS[access].label}
      </NativeButton>
      {traits.menu}
      {pressed ? <span className="sr-only" role="status">{sentence}</span> : null}
    </>
  );
}

/**
 * The new-thread screen's way into a project that has several repositories: a Repositories button in the context row that opens the
 * repository dialog. It draws nothing unless the service reports two or more repositories for the project, so every other project
 * keeps today's New thread. The Engine and Permission rows are the composer's own pickers, so a choice made in either shows in both.
 */
export function RepoStart({ project, engines, engine, model, effort, options = {}, overridden = false, access, crew: providedCrew, onModel, onAccess }: {
  project: { id: string; name: string };
  engines: EngineStatus[];
  engine: EngineStatus;
  model: string | null;
  effort?: string | null;
  options?: Record<string, string>;
  overridden?: boolean;
  access: PermissionMode;
  crew?: DraftCrewControls;
  onModel(choice: ModelChoice): void;
  onAccess(mode: PermissionMode): void;
}) {
  const { view } = useRepos(project.id);
  const [open, setOpen] = useState(false);
  const fallbackCrew = useDraftCrewControls(providedCrew ? null : project.id, false);
  const crew = providedCrew ?? fallbackCrew;
  const count = view?.repositories.length ?? 0;
  if (count < 2) return null;
  const refused = refusedModes(engine);
  const unmanaged = isUnmanaged(engine);
  const startModel = model ?? (crew.chief?.model && engine.id === crew.chief.engine ? "default" : null);
  const startEffort = effort != null
    ? effort
    : effort === null && crew.chief?.effort && engine.id === crew.chief.engine && (overridden || model !== crew.chief.model)
      ? ""
      : undefined;
  return (
    <div>
      <dt className="sr-only">Repositories</dt>
      <dd>
        <button type="button" className="context-action" aria-haspopup="dialog" aria-label={`Repositories: ${count}`} onClick={() => setOpen(true)}>
          <FolderGit2 size={12} strokeWidth={1.5} aria-hidden />
          {count} repositories
        </button>
        {open ? (
          <NewThreadDialog
            projectId={project.id}
            projectName={project.name}
            start={{
              engine: engine.id,
              model: startModel,
              ...(startEffort !== undefined ? { effort: startEffort } : {}),
              ...(Object.keys(options).length > 0 ? { options } : {}),
              permission_mode: access,
            }}
            engineControl={<ModelPickerTrigger engines={engines} selected={{ engine: engine.id, model }} onPick={onModel} />}
            permissionControl={unmanaged ? <UnmanagedLabel engine={engine} variant="text" icon={<ShieldOff size={12} strokeWidth={1.5} aria-hidden />} /> : <PermissionControl engine={engine} access={access} onAccess={onAccess} />}
            crew={crew}
            note={refused.length > 0 ? refusalSentence(engine.id, engine.name, refused) : null}
            onClose={() => setOpen(false)} />
        ) : null}
      </dd>
    </div>
  );
}
