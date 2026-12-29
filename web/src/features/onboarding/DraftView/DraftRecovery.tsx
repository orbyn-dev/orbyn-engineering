import { hasSnapshotReplay } from "../../snapshot";
import { useId } from "react";
import type { Project } from "../../../api/types";
import { SCRATCH, useDraftStore } from "../../../product/state/draftStore";
import { routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../ui/native";

export function MissingDraftProject({ projects, choose }: { projects: Project[]; choose(id: string): void }) {
  const launch = useDraftStore((state) => state.launch);
  const selectId = useId();
  const options: NativeSelectOption[] = [
    ...projects.map((project) => ({ value: project.id, label: `${project.name} · ${project.path}` })),
    { value: SCRATCH, label: "No project" },
  ];
  return <div className="page page-narrow">
    <h1 tabIndex={-1} data-page-title>Project unavailable</h1>
    <p>Choose a folder or continue without a project. Your draft stays here.</p>
    <ReviewLaunch onDismiss={() => undefined} />
    <div className="field">
      <label htmlFor={selectId}>Choose a project</label>
      <NativeSelect
        id={selectId}
        ariaLabel="Choose a project"
        placeholder="Select a folder"
        value=""
        options={options}
        disabled={!!launch}
        onChange={choose}
      />
    </div>
    <div><NativeButton onClick={() => void useWorkspace.getState().refreshProjects()}>Retry</NativeButton></div>
  </div>;
}

export function ReviewLaunch({ onDismiss }: { onDismiss(): void }) {
  const launch = useDraftStore((state) => state.launch);
  const missing = useDraftStore((state) => state.missingAttachments);
  const unavailable = useDraftStore((state) => state.recoveryUnavailable);
  const shots = useDraftStore((state) => state.snapShots);
  const attached = useDraftStore((state) => state.files.length + state.snapShots.length);
  return <>
    {unavailable && <p role="status">Recovery is unavailable after a reload. Check recent threads and attachments before sending.</p>}
    {missing && <div className="composer-error" role="alert">
      <p>Attachments didn’t survive the reload. Reattach files or use Point and Chat again before sending.</p>
      <NativeButton size="sm" onClick={() => useDraftStore.setState({ missingAttachments: false })}>
        {attached ? "Use current attachments" : "Continue without attachments"}
      </NativeButton>
    </div>}
    {launch?.phase === "uncertain" && <div className="composer-error" role="alert">
      <p>{launch.threadId ? "Thread created. Check whether the message arrived before sending again." :
        "Couldn’t confirm whether a thread was created. Check recent threads before sending again."}</p>
      {launch.threadId && <a href={routeHref({ name: "thread", id: launch.threadId })}>Review thread</a>}
      <NativeButton size="sm" onClick={() => {
        useDraftStore.setState({ launch: null });
        onDismiss();
      }}>{hasSnapshotReplay(shots) ? "Review draft for retry" : "Allow a new thread"}</NativeButton>
    </div>}
  </>;
}
