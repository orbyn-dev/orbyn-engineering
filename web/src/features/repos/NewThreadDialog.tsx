import { api, ApiFailure } from "../../api/client";
import { useId, useMemo, useState, type ReactNode } from "react";
import { navigate } from "../../product/state/route";
import { useThreadLogs } from "../../product/state/threadLogs";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { Field } from "../../ui/controls";
import { NativeButton, NativeSelect, StatusPill } from "../../ui/native";
import { ActionDialog } from "./ActionDialog";
import { reposApi, useRepos } from "./api";
import type { RepoRow, StartThreadInput } from "./contract";
import { canJoinThread, defaultTicks, plain, repoState, startLabel, STATE_LABEL } from "./model";
import { TrustDialog } from "./Dialogs";
import { checkBranchName } from "./scanModel";
import "./repos.css";

/** Optional Crew routing & SetupGate controls handed in by the host composer (`DraftView`/`RepoStart`). */
export interface NewThreadCrewControls {
  crewEnabled: boolean;
  blockedMessage: string;
  modeToggle: ReactNode;
  setupBanner: ReactNode;
  isBlockedFor: (text: string) => boolean;
  preflightCheck: (text: string, hasAttachments: boolean, selectedEngine?: string) => Promise<string | null>;
  rememberForThread: (threadId: string) => void;
  routeChannelPost: (
    threadId: string,
    text: string,
    hasAttachments: boolean,
    setError: (message: string | null) => void,
  ) => Promise<"admit" | "dispatched" | "blocked">;
}

function Choice({ row, ticked, branch, disabled, limitReached, onTick, onBranch }: {
  row: RepoRow; ticked: boolean; branch: string; disabled: boolean; limitReached: boolean; onTick(on: boolean): void; onBranch(branch: string): void;
}) {
  const id = useId();
  const joinable = canJoinThread(row);
  const state = repoState(row);
  return (
    <li className="repos-pick" data-dim={!joinable || undefined}>
      <label htmlFor={id} className="repos-pick-choice">
        <span className="repos-pick-check">
          <input id={id} type="checkbox" checked={ticked} disabled={disabled || !joinable || (!ticked && limitReached)} onChange={(event) => onTick(event.target.checked)} />
        </span>
        <span className="repos-pick-text">
          <span className="repos-name">{plain(row.name)}</span>
          <code className="repos-path">{plain(row.path)}</code>
        </span>
      </label>
      <NativeSelect
        ariaLabel={`Branch in ${plain(row.name)}`}
        className="repos-branch-pick"
        value={branch}
        disabled={disabled || !joinable || row.branches.length === 0}
        options={(row.branches.length === 0 ? [row.branch ?? ""] : row.branches).map((name) => ({ value: name, label: plain(name) }))}
        onChange={onBranch}
      />
      <StatusPill tone={state === "trusted" ? "done" : "waiting"} label={STATE_LABEL[state]} />
    </li>
  );
}

/** One labelled row of the dialog, the label beside the control the host puts in it. */
const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="repos-start-row"><span className="repos-start-label">{label}</span><span className="repos-start-control">{children}</span></div>
);

/** `400 invalid` rejections that belong to the `Branch name` field rather than the dialog footer. */
const isBranchFailure = (failure: unknown): failure is ApiFailure =>
  failure instanceof ApiFailure &&
  (failure.code === "invalid" || failure.status === 400) &&
  (failure.message.includes("already has a branch named ") ||
    failure.message === "That is not a valid branch name.");

/**
 * New thread in a project with several repositories: which of them the thread works in, the branch each starts from, the optional
 * first message, and the engine and permission it starts with. An untrusted repository is dimmed and cannot be ticked, so nothing runs
 * in one. Start is one click and one write. A permission the engine does not offer is refused by the service
 * (`permission_mode_unsupported`, 400) before anything is made: the reason shows and the dialog stays open. A first message that is
 * not empty is queued as the thread's first turn; the service's refusal shows the same way. An untrusted repository is listed but
 * cannot be ticked.
 *
 * The engine and permission pickers are the new-thread flow's own: the host that already owns them hands them in as `engineControl`
 * and `permissionControl`, with the choice they edit as `start`, so this feature does not import the thread feature (which imports
 * this one). `note` is the one sentence that says which permission modes the engine does not offer.
 */
export function NewThreadDialog({ projectId, projectName, start, engineControl, permissionControl, crew, note, onClose }: {
  projectId: string;
  projectName: string;
  /** The engine, model, effort, options and permission the thread starts with, as the host's pickers hold them right now. */
  start: Pick<StartThreadInput, "engine" | "model" | "effort" | "options" | "permission_mode">;
  engineControl: ReactNode;
  permissionControl: ReactNode;
  crew?: NewThreadCrewControls;
  note?: string | null;
  onClose(): void;
}) {
  const { view, reload } = useRepos(projectId);
  const putThread = useWorkspace((state) => state.putThread);
  const pushToast = useUi((state) => state.pushToast);
  const [edit, setEdit] = useState<{ ticked: string[]; branches: Record<string, string> } | null>(null);
  const listLabelId = useId();
  const rows = view?.repositories ?? [];
  const limit = view?.max_per_thread ?? 8;
  const joinable = rows.filter(canJoinThread);
  const ticked = useMemo(() => edit?.ticked ?? (view ? defaultTicks(view.repositories, limit) : []), [edit, view, limit]);
  const branches = edit?.branches ?? {};
  const baseOf = (row: RepoRow) => branches[row.id] ?? row.branch ?? row.branches[0] ?? "";
  const [branchText, setBranchText] = useState("");
  const [branchServerError, setBranchServerError] = useState<string | null>(null);
  // Optional: queued as the thread's first turn when it is not empty. Trimming happens at start.
  const [messageText, setMessageText] = useState("");
  // Repositories the service refused as not trusted (`409 repo_untrusted`), read again from the project's list: the trust prompt is offered for each.
  const [untrusted, setUntrusted] = useState<RepoRow[]>([]);
  const [trusting, setTrusting] = useState<RepoRow | null>(null);
  // A task folder (2 or more repositories) shares one branch name. Left empty, the service makes one name.
  const taskFolder = ticked.length >= 2;
  const branchCheck = branchText.trim() === "" ? null : checkBranchName(branchText);
  const branchError = taskFolder && branchCheck && !branchCheck.ok ? branchCheck.reason : undefined;
  const shownBranchError = branchError ?? branchServerError ?? undefined;
  const branchBad = branchError !== undefined;
  const refused = rows.filter((row) => !canJoinThread(row) && repoState(row) === "untrusted");
  // The service wants two to `limit` repositories; one repository uses the normal New thread. It still decides: this only keeps the button honest.
  const needsTwo = ticked.length < 2;
  const allSelected = joinable.every((row) => ticked.includes(row.id)) || ticked.length >= limit;
  /** `409 repo_untrusted`: read the list again and offer the trust prompt for each chosen repository that is not trusted now. The message stays as the service wrote it. */
  const onRefused = async (failure: unknown): Promise<never> => {
    if (failure instanceof ApiFailure && failure.code === "repo_untrusted") {
      const fresh = await reposApi().list(projectId).catch(() => null);
      setUntrusted((fresh?.repositories ?? []).filter((row) => ticked.includes(row.id) && !row.trusted));
      reload();
    }
    throw failure;
  };
  const change = (next: Partial<{ ticked: string[]; branches: Record<string, string> }>) => {
    if (next.ticked !== undefined) setBranchServerError(null);
    setEdit({ ticked, branches, ...next });
  };
  const selectAll = () => {
    const joinableIds = new Set(joinable.map((row) => row.id));
    const picked = new Set(ticked.filter((id) => joinableIds.has(id)));
    for (const row of joinable) {
      if (picked.size >= limit) break;
      picked.add(row.id);
    }
    change({ ticked: joinable.filter((row) => picked.has(row.id)).map((row) => row.id) });
  };
  const selectNone = () => change({ ticked: [] });
  const crewBlocked = Boolean(crew?.crewEnabled && crew.isBlockedFor(messageText.trim()));
  return (
    <>
    <ActionDialog title={<>New thread in {plain(projectName)} <StatusPill tone="preview" label="Beta" /></>} confirmLabel={startLabel(ticked.length)} disabled={needsTwo || ticked.length > limit || !view || branchBad || crewBlocked} className="repos-new-thread"
      onClose={onClose}
      onFailure={(failure) => {
        if (!isBranchFailure(failure)) return false;
        setBranchServerError(failure.message);
        return true;
      }}
      onConfirm={async () => {
        setBranchServerError(null);
        const message = messageText.trim();
        const routeViaCrew = Boolean(crew?.crewEnabled && message !== "");
        if (crew?.crewEnabled) {
          const preBlock = await crew.preflightCheck(message, false, start.engine);
          if (preBlock) throw new ApiFailure("setup_gate", preBlock, 409);
        }
        const thread = await reposApi().startThread(projectId, {
          repos: ticked.map((repoId) => ({ repo_id: repoId, base_branch: baseOf(rows.find((row) => row.id === repoId)!) })),
          ...start,
          ...(taskFolder && branchCheck?.ok ? { branch_name: branchCheck.name } : {}),
          ...(message === "" || routeViaCrew ? {} : { message }),
        })
          .catch((failure: unknown) => {
            // The engine does not offer this permission mode: say so, and the dialog stays open for another choice.
            if (failure instanceof ApiFailure && failure.code === "permission_mode_unsupported") throw new ApiFailure(failure.code, `This engine does not offer that permission. ${failure.message} Pick another permission and start again.`, failure.status);
            return onRefused(failure);
          });
        if (routeViaCrew && crew) {
          let routeError: string | null = null;
          try {
            const outcome = await crew.routeChannelPost(thread.id, message, false, (msg) => {
              routeError = msg;
            });
            if (outcome === "blocked") {
              throw new ApiFailure("setup_gate", routeError ?? crew.blockedMessage, 409);
            }
            if (outcome === "admit") {
              const runTurn = {
                ...(start.effort ? { effort: start.effort } : {}),
                ...(start.options && Object.keys(start.options).length > 0 ? { options: start.options } : {}),
              };
              const run = Object.keys(runTurn).length > 0
                ? await api.startRun(thread.id, message, [], runTurn)
                : await api.startRun(thread.id, message, []);
              useThreadLogs.getState().addPrompt(thread.id, { runId: run.id, text: message });
            }
          } catch (failure) {
            // The thread and its worktrees belong to a start that never happened: remove them
            // before the dialog shows why, so a retry does not pile up orphaned checkouts.
            await api.deleteThread(thread.id).catch(() => undefined);
            throw failure;
          }
        }
        putThread(thread);
        crew?.rememberForThread(thread.id);
        pushToast(`Started a thread in ${ticked.length === 1 ? "1 repository" : `${ticked.length} repositories`}`);
        navigate({ name: "thread", id: thread.id });
      }}>
      <p className="field-hint">Pick the repositories this thread works in. Each one gets its own branch for the thread.</p>
      {view ? (
        <>
          {rows.length >= 2 ? (
            <div className="repos-picks-head">
              <span id={listLabelId} className="repos-start-label">Repositories</span>
              <span className="repos-picks-actions" role="group" aria-label="Repository selection">
                <NativeButton size="sm" variant="ghost" disabled={allSelected} onClick={selectAll}>Select all</NativeButton>
                <NativeButton size="sm" variant="ghost" disabled={ticked.length === 0} onClick={selectNone}>Select none</NativeButton>
              </span>
            </div>
          ) : null}
          <ul className="repos-picks" aria-labelledby={rows.length >= 2 ? listLabelId : undefined} aria-label={rows.length >= 2 ? undefined : "Repositories"}>
            {rows.map((row) => (
              <Choice key={row.id} row={row} ticked={ticked.includes(row.id)} branch={baseOf(row)} disabled={false} limitReached={ticked.length >= limit}
                onTick={(on) => change({ ticked: on ? [...ticked, row.id] : ticked.filter((entry) => entry !== row.id) })}
                onBranch={(name) => change({ branches: { ...branches, [row.id]: name } })} />
            ))}
          </ul>
        </>
      ) : <p className="field-hint">Loading repositories…</p>}
      {taskFolder ? (
        <Field label="Branch name (optional)" hint="Same branch name is cut across every chosen repository" error={shownBranchError}>
          {(field) => <input {...field} className="dialog-field mono" value={branchText} placeholder="Leave blank to generate one name" spellCheck={false} maxLength={200} onChange={(event) => { setBranchText(event.target.value); setBranchServerError(null); }} />}
        </Field>
      ) : null}
      <Field label="First message" hint="Optional. The thread starts on this message. Leave it empty to start without one.">
        {(field) => <textarea {...field} className="dialog-field" rows={3} value={messageText} onChange={(event) => setMessageText(event.target.value)} />}
      </Field>
      {crew?.setupBanner}
      {crew?.modeToggle ? <Row label="Chief of Staff">{crew.modeToggle}</Row> : null}
      <Row label="Model">{engineControl}</Row>
      <Row label="Permission">{permissionControl}</Row>
      {note ? <p className="field-hint" role="note">{note}</p> : null}
      {refused.length > 0 ? <p className="field-hint" role="note">{refused.map((row) => plain(row.name)).join(", ")} {refused.length === 1 ? "is" : "are"} not trusted, so it cannot be included. Trust it in Settings › Projects.</p> : null}
      {ticked.length >= limit ? <p className="field-hint" role="note">A thread works in up to {limit} repositories.</p> : null}
      {needsTwo && view ? <p className="field-hint" role="note">Choose two or more repositories. A thread in one repository starts from the normal New thread.</p> : null}
      {untrusted.length > 0 ? (
        <div className="repos-start-trust">
          {untrusted.map((row) => <NativeButton key={row.id} size="sm" onClick={() => setTrusting(row)}>Trust {plain(row.name)}…</NativeButton>)}
        </div>
      ) : null}
    </ActionDialog>
    {trusting ? <TrustDialog projectId={projectId} repo={trusting} onClose={() => setTrusting(null)} onDone={() => { setUntrusted((rows) => rows.filter((row) => row.id !== trusting.id)); setTrusting(null); reload(); }} /> : null}
    </>
  );
}
