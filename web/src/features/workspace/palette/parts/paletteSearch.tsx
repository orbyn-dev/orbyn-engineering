import { TriangleAlert } from "lucide-react";
import { api, pullsApi } from "../../api";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { parseRoute } from "../../../../product/state/route";
import type { PaletteStart } from "../../../../product/state/ui";
import { NativeButton } from "../../../../ui/native";
import { TrustOffer, usePickedRepo, useThreadRepos } from "../../../repos";

export const searchTitle: Partial<Record<PaletteStart, string>> = {
  files: "Go to file",
  search: "Search in project",
};

/** The thread and repository one file read named, carried with its rows so a row opens where it was found. */
interface FileScope {
  threadId: string;
  repoId: string | undefined;
}

/**
 * One answer to the file palette: the rows the read found, and the scope that read named. The two travel together, so a row
 * always opens in the repository it was found in. The rows and the chip's repository otherwise change in different renders:
 * the chip reads state that moves at once, while `useAsync` drops its old data in an effect, so one committed render shows
 * rows found in the previous repository against the new one, and a selection landing there would open the wrong file (#1777).
 */
interface FileFound {
  hits: Awaited<ReturnType<typeof api.searchFiles>>;
  scope: FileScope;
  /** Set when the service refused the read because the repository is not trusted (`409 repo_untrusted`). */
  refused: ReturnType<typeof toFailure> | null;
}

const NOTHING_FOUND: FileFound = { hits: [], scope: { threadId: "", repoId: undefined }, refused: null };

/** Files or text in the open thread's checkout, read in the repository the explorer's chip names. */
export function useCheckoutSearch(start: PaletteStart, query: string) {
  const route = parseRoute(window.location.hash);
  const threadId = route.name === "thread" ? route.id : null;
  const content = start === "search";
  const searching = threadId !== null && searchTitle[start] !== undefined;
  // A multi-repository thread searches the repository its chip names, the primary until the person picks
  // another: the read carries that `repo_id`, and absent (an ordinary thread, or the primary) is unchanged.
  const { repos, settled } = useThreadRepos(threadId ?? "", 0, searching);
  const repoId = usePickedRepo(threadId ?? "", repos).repoId;
  // The thread's repository list is read before the search: until it answers the chosen repository is unknown, so a search
  // now would be the primary's even while the explorer's chip names another, and its files would open in the wrong repository.
  // A settled, ordinary or failed read searches the primary as before.
  const ready = !searching || settled;
  const key = `palette:${start}:${threadId ?? ""}:${ready ? repoId ?? "primary" : "pending"}:${query}`;
  const found = useAsync<FileFound>(key, async (signal) => {
    // The scope is captured with the answer, not read again when a row is picked: it is the repository this read named.
    const scope = { threadId: threadId ?? "", repoId };
    if (!ready || !threadId || !query.trim() || !searchTitle[start]) return { hits: [], scope, refused: null };
    try {
      return { hits: await api.searchFiles(threadId, query.trim(), content, signal, repoId), scope, refused: null };
    } catch (error) {
      // The service refuses a read in a repository that is not trusted (`409 repo_untrusted`): the palette says so and offers
      // the trust prompt instead of drawing an empty list. The refusal belongs to the repository it was asked about, so it
      // carries that scope too. Every other outcome is the read's own error.
      const failure = toFailure(error);
      if (failure.status === 409 && failure.code === "repo_untrusted") return { hits: [], scope, refused: failure };
      throw error;
    }
  });
  return { found: found.data ?? NOTHING_FOUND, retry: found.reload };
}

const MESSAGE_SEARCH_MIN = 2;
const MESSAGE_SEARCH_DELAY_MS = 150;

/**
 * What "Go to file" and "Search in project" say when the service refuses the read because the repository is not trusted
 * (`409 repo_untrusted`): its own message as text, in the palette's own note line, and the shared trust offer a refused file read
 * shows (`TrustOffer`), so the repository can be trusted from here and the search read again. Trusting does not repeat the read;
 * the person's next keystroke, or the offer's own done, reads again.
 */
export function FilesNote({ message, threadId, repoId, onRetry }: { message: string; threadId: string | null; repoId: string | undefined; onRetry(): void }) {
  return (
    <div className="palette-note" role="status">
      <TriangleAlert className="palette-note-icon" size={14} aria-hidden />
      {threadId && repoId
        ? <TrustOffer threadId={threadId} repoId={repoId} message={message} onDone={onRetry} />
        : <span>{message}</span>}
    </div>
  );
}

/** Whole messages across threads. The service decides when a query is long enough. */
export function useMessageSearch(query: string, enabled: boolean) {
  const needle = query.trim();
  const hits = useAsync(`palette:messages:${enabled ? needle : ""}`, async (signal) => {
    if (!enabled || needle.length < MESSAGE_SEARCH_MIN) return [];
    await new Promise((done) => setTimeout(done, MESSAGE_SEARCH_DELAY_MS));
    if (signal.aborted) return [];
    return (await api.searchMessages(needle, signal)).hits;
  });
  return hits.data ?? [];
}

type PullList = Awaited<ReturnType<typeof pullsApi.list>>;
type PullEntry = PullList["pulls"][number];

/**
 * Open pull requests across projects, read from the list the Pull requests page uses, only once a query is typed.
 * A project whose forge could not be read is named by the service in the list's own `failed` rows rather than by
 * failing the whole answer, so those rows are what mark the group unreadable. Retry is the person's own re-read: the
 * service keeps a list for a while, so it asks for a fresh one instead of the answer it already served.
 */
export function usePullSearch(query: string, enabled: boolean): { pulls: PullEntry[]; status: "idle" | "loading" | "error"; retry(): void } {
  const on = enabled && query.trim().length >= MESSAGE_SEARCH_MIN;
  const list = useAsync<PullList>(`palette:pulls:${on ? "on" : "off"}`, async (signal, how) => {
    if (!on) return { pulls: [], failed: [] };
    return pullsApi.list("open", "", signal, undefined, how.force);
  });
  const unreadable = list.status === "error" || (list.data?.failed ?? []).length > 0;
  return {
    pulls: list.data?.pulls ?? [],
    status: !on ? "idle" : list.status === "loading" ? "loading" : unreadable ? "error" : "idle",
    retry: list.reloadNow,
  };
}

/**
 * What the palette says in the Pull requests group while the list is read or cannot be (palette-prs-loading,
 * palette-prs-unreadable). A partial read can have rows under the group's heading already, so `heading` is false then:
 * the note sits under the one heading those rows drew.
 */
export function PullsNote({ status, heading, onRetry }: { status: "loading" | "error"; heading: boolean; onRetry(): void }) {
  return (
    <div>
      {heading ? <div className="palette-group" role="presentation">Pull requests</div> : null}
      <div className="palette-note" role="status">
        {status === "error" ? <TriangleAlert className="palette-note-icon" size={14} aria-hidden /> : null}
        <span>{status === "loading" ? "Looking for pull requests…" : "Couldn’t read pull requests. Threads and commands still work."}</span>
        {status === "error" ? <NativeButton size="sm" onClick={onRetry}>Retry</NativeButton> : null}
      </div>
    </div>
  );
}
