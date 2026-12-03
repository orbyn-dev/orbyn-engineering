// The read-only banner of Settings › Crew › Path classes (frame classes-readonly): the file the classes were read from is in another
// worktree than the thread the person last had open, so the classes can be read here and not changed from that thread. The rules
// still apply to the repo's tasks wherever they run. A project read labels the checkout by its folder name (never a branch), so the
// comparison is by folder name on both sides: the thread's checkout folder, which is its worktree's folder or its own.
import type { CrewClassesView } from "../../../../generated/CrewClassesView";
import type { Thread } from "../../../../api/types";
import { navigate } from "../../../../product/state/route";
import { useDraftStore, worktreePurpose } from "../../../../product/state/draftStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { Button } from "../../../../ui/controls";

/** The folder name of a thread's checkout: its worktree's folder, else its own working folder. */
export const threadCheckout = (thread: Thread): string => worktreePurpose(thread.worktree?.path ?? thread.cwd);

/** The thread the person last had open, when it is one this page may compare with (same project, known). */
function useOpenThread(project: string): Thread | null {
  const id = useUi((state) => state.lastThreadId);
  const threads = useWorkspace((state) => state.threads);
  const thread = id ? threads[id] : undefined;
  return thread && thread.project_id === project ? thread : null;
}

export function ClassesReadOnly({ project, view }: { project: string; view: Pick<CrewClassesView, "worktree" | "linked_worktree"> }) {
  const thread = useOpenThread(project);
  const threads = useWorkspace((state) => state.threads);
  if (!thread || !view.worktree || threadCheckout(thread) === view.worktree) return null;
  const label = view.worktree;
  // A thread in the file's checkout can be started only where the app knows how to reuse it: the primary checkout, or a linked one
  // a thread of ours already works in.
  const owner = view.linked_worktree ? Object.values(threads).find((one) => one.project_id === project && one.worktree !== null && worktreePurpose(one.worktree.path) === label) : null;
  const canStart = view.linked_worktree ? Boolean(owner?.worktree) : true;
  const start = () => {
    const drafts = useDraftStore.getState();
    drafts.setReuseWorktree(owner?.worktree ? worktreePurpose(owner.worktree.path) : null);
    drafts.setCurrentCheckout(!view.linked_worktree);
    navigate({ name: "new", projectId: project });
  };
  return (
    <div className="ap-banner ap-banner-plain" role="note" aria-label="Read-only" data-frame="classes-readonly">
      <p><b>Read-only · not this thread’s worktree</b><br />.orbyn/crew.json is in {view.linked_worktree ? "the worktree" : "the checkout"} {label}. Classes here can be read, not changed.</p>
      {canStart ? <span className="ap-banner-acts"><Button small onClick={start}>Start a thread here</Button></span> : null}
    </div>
  );
}
