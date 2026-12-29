import { create } from "zustand";
import { readDraftRecovery, saveDraftRecovery, type DraftRecovery } from "./draftRecovery";
import { routeHref } from "./route";
import { useUi } from "./ui";

export const DRAFT_KEY = "new-thread";

/** A Snap Shot held for the thread the person has not made yet. The source stays opaque to the store. */
export interface DraftSnapShot {
  key: string;
  file: File;
  name: string;
  preview: string;
  source: unknown;
  captureId: string;
}
export const SCRATCH = "scratch";

/** What waits for a thread that doesn't exist yet, or for a composer that isn't open. */
interface DraftStore extends DraftRecovery {
  /** Keep Solo across a trip to Team setup without changing the project's default. */
  soloSetupProject: string | null;
  /** A one-use selection from the draft picker. Never persisted or inferred from a route. */
  pendingTrust: { projectId: string; apply(): void } | null;
  /** Files for the next new thread, so a project switch or the trust step keeps them. */
  files: File[];
  setFiles(files: File[]): void;
  /** Snap Shot drafts for the next new thread, kept like its files. */
  snapShots: DraftSnapShot[];
  setSnapShots(snapShots: DraftSnapShot[]): void;
  /** A worktree the next new thread reuses, by its purpose. */
  reuseWorktree: string | null;
  setReuseWorktree(purpose: string | null): void;
  /** The next new thread works in the project's own checkout, whatever the device default is. Taken once. */
  currentCheckout: boolean;
  setCurrentCheckout(on: boolean): void;
  /** Files dropped on a thread's row, on their way to its composer. */
  dropped: Record<string, File[]>;
  drop(threadId: string, files: File[]): void;
  takeDropped(threadId: string): File[];
}

export const useDraftStore = create<DraftStore>((set, get) => ({
  ...readDraftRecovery(useUi.getState().draftProject),
  pendingTrust: null,
  soloSetupProject: null,
  files: [],
  setFiles: (files) => set({ files }),
  snapShots: [],
  setSnapShots: (snapShots) => set({ snapShots }),
  reuseWorktree: null,
  setReuseWorktree: (reuseWorktree) => set({ reuseWorktree }),
  currentCheckout: false,
  setCurrentCheckout: (currentCheckout) => set({ currentCheckout }),
  dropped: {},
  drop: (threadId, files) =>
    set((state) => ({ dropped: { ...state.dropped, [threadId]: [...(state.dropped[threadId] ?? []), ...files] } })),
  takeDropped(threadId) {
    const { [threadId]: taken = [], ...others } = get().dropped;
    set({ dropped: others });
    return taken;
  },
}));

/** The folder name is the purpose the service made the worktree from. */
export const worktreePurpose = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? "";

export function hasNewDraft(text: string | undefined): boolean {
  const draft = useDraftStore.getState();
  return Boolean(text?.trim() || draft.files.length || draft.snapShots.length || draft.missingAttachments || draft.launch);
}

function keepRecovery(draft: DraftStore) {
  const attachments = Boolean(draft.files.length || draft.snapShots.length || draft.missingAttachments);
  const saved = saveDraftRecovery(useUi.getState().draftProject, draft.launch, attachments);
  if (draft.recoveryUnavailable === saved) useDraftStore.setState({ recoveryUnavailable: !saved });
}

useDraftStore.subscribe((draft, old) => {
  if (draft.launch !== old.launch || draft.files !== old.files || draft.snapShots !== old.snapShots
    || draft.missingAttachments !== old.missingAttachments) keepRecovery(draft);
});

useUi.subscribe((ui, old) => {
  if (ui.draftProject === old.draftProject) return;
  const draft = useDraftStore.getState();
  if (!draft.files.length && !draft.snapShots.length && !draft.missingAttachments && !draft.launch) return;
  keepRecovery(draft);
  if (!useDraftStore.getState().recoveryUnavailable) saveDraftRecovery(old.draftProject, null, false);
});

/** A background clone, another draft or a pending send must never redirect the original draft. */
export function draftProjectSelection() {
  const ui = useUi.getState();
  if (ui.palette !== "add-draft-project") return null;
  const draftProject = ui.draftProject;
  const message = ui.drafts[DRAFT_KEY];
  const { files, snapShots, launch, missingAttachments } = useDraftStore.getState();
  const source = window.location.hash;
  const unchanged = () => {
    const current = useUi.getState();
    const draft = useDraftStore.getState();
    return !launch && !draft.launch && current.draftProject === draftProject && current.drafts[DRAFT_KEY] === message
      && draft.files === files && draft.snapShots === snapShots && draft.missingAttachments === missingAttachments;
  };
  return (projectId: string, trusted: boolean) => {
    if (window.location.hash !== source || useUi.getState().palette !== "add-draft-project" || !unchanged()) return false;
    const apply = () => {
      if (!unchanged()) return;
      if (projectId !== draftProject) useDraftStore.getState().setReuseWorktree(null);
      useUi.getState().setPrefs({ draftProject: projectId });
    };
    if (trusted) apply();
    else awaitTrustVisit(projectId, apply);
    return true;
  };
}

// The trust screen can load lazily. Cancel on departure even if it never got to claim the selection.
function awaitTrustVisit(projectId: string, apply: () => void) {
  const target = routeHref({ name: "trust", projectId, threadId: null });
  const pendingTrust = { projectId, apply: () => { if (window.location.hash === target) apply(); } };
  const leave = (event: HashChangeEvent) => {
    if (window.location.hash !== target || (event.newURL && new URL(event.newURL).hash !== target)) {
      useDraftStore.setState({ pendingTrust: null });
    }
  };
  useDraftStore.setState({ pendingTrust });
  window.addEventListener("hashchange", leave);
  const unsubscribe = useDraftStore.subscribe((draft) => {
    if (draft.pendingTrust === pendingTrust) return;
    window.removeEventListener("hashchange", leave);
    unsubscribe();
  });
}
