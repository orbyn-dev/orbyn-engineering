import type { EngineStatus, PermissionMode, Project, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { useDraftStore } from "../../../../product/state/draftStore";
import { navigate } from "../../../../product/state/route";
import { useLiveVoiceCallStore } from "../../../voice";
import { api } from "../../api";
import type { DraftModelDefaultsResult } from "../../useDraftModelDefaults";
import type { DraftCrewControls } from "../DraftCrewControls";
import { buildDraftCreateThreadPayload, resolveDraftWorktreePurpose } from "../draftHelpers";

const NO_ENGINE_ERROR = "Select an installed agent before starting voice chat.";
const VOICE_CHAT_TITLE = "Voice chat";

export interface StartDraftVoiceArgs {
  project: Project | null; engine: EngineStatus | null;
  pickedModel: string | null; pickedEffort: string | null; extras: Record<string, string>;
  access: PermissionMode; unmanaged: boolean;
  worktree: string | null; reused: string | null; baseBranch: string;
  busy: boolean; pending: boolean; accessPending: boolean;
  checkoutLoading: boolean; checkoutError: string | null;
  modelDefaults: Pick<DraftModelDefaultsResult, "loading" | "error" | "overridden">;
  draftCrew: Pick<DraftCrewControls, "chief" | "setupBlocked" | "blockedMessage" | "rememberForThread">;
  untrusted: () => boolean; isActive: () => boolean;
  setBusy: (busy: boolean) => void; setError: (error: string | null) => void;
  putThread: (thread: Thread) => void; adoptLayout: (threadId: string) => void;
  setReused: (purpose: string | null) => void;
}

/** Creates a thread for the draft, applies its permission mode, binds live voice, and navigates. */
export async function startDraftVoice(args: StartDraftVoiceArgs): Promise<void> {
  const { project, engine, pickedModel, pickedEffort, extras, worktree, reused, baseBranch, modelDefaults, draftCrew } = args;
  if (args.busy || args.pending || args.accessPending || args.checkoutLoading || modelDefaults.loading || useDraftStore.getState().launch) return;
  if (args.untrusted()) return;
  const blocked = args.checkoutError ?? modelDefaults.error ?? (draftCrew.setupBlocked ? draftCrew.blockedMessage : null) ?? (!engine ? NO_ENGINE_ERROR : null);
  if (blocked || !engine) { args.setError(blocked ?? NO_ENGINE_ERROR); return; }

  let ownedLaunch: { phase: "sending"; threadId: string | null } = { phase: "sending", threadId: null };
  useDraftStore.setState({ launch: ownedLaunch });
  args.setBusy(true);
  args.setError(null);
  try {
    const purpose = resolveDraftWorktreePurpose(worktree, reused, VOICE_CHAT_TITLE);
    const created = await api.createThread(
      buildDraftCreateThreadPayload({
        projectId: project?.id ?? null,
        engine: engine.id,
        model: pickedModel,
        effort: pickedEffort,
        options: extras,
        modelDefaultsOverridden: modelDefaults.overridden,
        chief: draftCrew.chief,
        title: VOICE_CHAT_TITLE,
        purpose,
        reused,
        branchSeed: VOICE_CHAT_TITLE,
        baseBranch,
      }),
    );
    if (useDraftStore.getState().launch === ownedLaunch) {
      ownedLaunch = { phase: "sending", threadId: created.id };
      useDraftStore.setState({ launch: ownedLaunch });
    }
    if (!args.isActive()) { await api.deleteThread(created.id).catch(() => undefined); return; }

    let thread = created;
    if (!args.unmanaged && args.access !== (created.lifecycle?.permission_mode ?? "full_access")) {
      try {
        thread = await api.patchThread(created.id, { permission_mode: args.access });
      } catch (patchFailure) {
        await api.deleteThread(created.id).catch(() => undefined);
        throw patchFailure;
      }
      if (!args.isActive()) { await api.deleteThread(created.id).catch(() => undefined); return; }
    }

    if (useDraftStore.getState().launch === ownedLaunch) useDraftStore.setState({ launch: null });
    args.putThread(thread);
    draftCrew.rememberForThread(thread.id);
    args.adoptLayout(thread.id);
    args.setReused(null);
    args.setBusy(false);
    void useLiveVoiceCallStore.getState().startCall({ threadId: thread.id });
    navigate({ name: "thread", id: thread.id });
  } catch (failure) {
    if (args.isActive()) { args.setError(toFailure(failure).message); args.setBusy(false); }
  } finally {
    if (useDraftStore.getState().launch === ownedLaunch) useDraftStore.setState({ launch: null });
  }
}
