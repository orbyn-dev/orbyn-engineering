import type { Project } from "../../../api/types";
import { SCRATCH, useDraftStore } from "../../../product/state/draftStore";
import { routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";

export function MissingDraftProject({ projects, choose }: { projects: Project[]; choose(id: string): void }) {
  const launch = useDraftStore((state) => state.launch);
  return <div className="page page-narrow">
    <h1 tabIndex={-1} data-page-title>Project unavailable</h1>
    <p>Choose a folder or continue without a project. Your draft stays here.</p>
    <ReviewLaunch onDismiss={() => undefined} />
    <label className="field">Choose a project
      <select disabled={!!launch} value="" onChange={(event) => choose(event.target.value)}>
        <option value="" disabled>Select a folder</option>
        {projects.map((project) => <option key={project.id} value={project.id}>{project.name} · {project.path}</option>)}
        <option value={SCRATCH}>No project</option>
      </select>
    </label>
    <div><Button onClick={() => void useWorkspace.getState().refreshProjects()}>Retry</Button></div>
  </div>;
}

export function ReviewLaunch({ onDismiss }: { onDismiss(): void }) {
  const launch = useDraftStore((state) => state.launch);
  const missing = useDraftStore((state) => state.missingAttachments);
  const unavailable = useDraftStore((state) => state.recoveryUnavailable);
  const attached = useDraftStore((state) => state.files.length + state.snapShots.length);
  return <>
    {unavailable && <p role="status">Recovery is unavailable after a reload. Check recent threads and attachments before sending.</p>}
    {missing && <div className="composer-error" role="alert">
      <p>Attachments didn’t survive the reload. Reattach files or capture a new Snap Shot before sending.</p>
      <Button type="button" small onClick={() => useDraftStore.setState({ missingAttachments: false })}>
        {attached ? "Use current attachments" : "Continue without attachments"}
      </Button>
    </div>}
    {launch?.phase === "uncertain" && <div className="composer-error" role="alert">
      <p>{launch.threadId ? "Thread created. Check whether the message arrived before sending again." :
        "Couldn’t confirm whether a thread was created. Check recent threads before sending again."}</p>
      {launch.threadId && <a href={routeHref({ name: "thread", id: launch.threadId })}>Review thread</a>}
      <Button type="button" small onClick={() => {
        useDraftStore.setState({ launch: null });
        onDismiss();
      }}>Allow a new thread</Button>
    </div>}
  </>;
}
