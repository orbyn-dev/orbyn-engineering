import { ChevronDown, ChevronRight, RefreshCw } from "lucide-react";
import { useContext, useLayoutEffect, useRef, useState } from "react";
import type { ForgeStatus } from "../../../api/types";
import type { PullWorkItem } from "../../../generated/PullWorkItem";
import { useWaited } from "../../../lib/motion";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { Button, IconButton } from "../../../ui/controls";
import { pullsIn } from "../api";
import { hostLink, PullHost } from "./pullHost";
import { usePullRepo } from "./pullRepo";
import "./pullWorkItems.css";

type Props = {
  projectId: string;
  number: number;
  account?: ForgeStatus;
  offline: boolean;
  refreshPull(): void;
};

function itemLink(item: PullWorkItem) {
  try {
    const url = new URL(item.url);
    if (url.origin === "https://dev.azure.com" && !url.username && !url.password && !url.search && !url.hash &&
      /^\/[^/]+\/[^/]+\/_workitems\/edit\/\d+$/.test(url.pathname) && url.pathname.endsWith(`/${item.id}`)) return url.href;
  } catch {
    // Keep the item's title available when the host link cannot be verified.
  }
  return null;
}

/** Reset the disclosure, draft and pending results when the reviewed resource or account changes. */
export function PullWorkItemsCard({ account, ...props }: Props) {
  const detail = useContext(PullHost);
  const repo = usePullRepo();
  if (detail?.forge !== "azure") return null;
  const key = JSON.stringify([props.projectId, repo, props.number, detail.pull.url, detail.head_sha, detail.pull.state, props.offline, account]);
  return <WorkItems key={key} {...props} head={detail.head_sha} open={detail.pull.state === "open"} />;
}

type Failure = { code: string; status: number; id?: number };

function failureMessage({ code, status, id }: Failure) {
  if (code === "person_required") return "Open Orbyn on this computer to change work item links.";
  if (status === 401 || status === 403) return "Check your account and permissions in Azure DevOps.";
  if (code === "invalid_input") return "Check that the pull request and work items belong to this Azure project, then refresh work items.";
  if (code === "git_failed") return "Check your Azure DevOps sign-in and project access, then refresh work items.";
  if (id) return `Couldn’t confirm the change to #${id}. Refresh work items before trying again.`;
  return "Work items unavailable. Check the links in Azure DevOps.";
}

function WorkItems(props: Props & { head: string | null; open: boolean }) {
  const [expanded, setExpanded] = useState(false);
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState<number | null>(null);
  const [problem, setProblem] = useState<Failure | null>(null);
  const rowRefs = useRef(new Map<number, HTMLDivElement>());
  const inputRef = useRef<HTMLInputElement>(null);
  const toggleRef = useRef<HTMLButtonElement>(null);
  const pendingUnlinkRef = useRef<{ removedId: number; fallbackId: number | null } | null>(null);
  const { projectId, number, head, open, offline, refreshPull } = props;
  const repo = usePullRepo();
  const api = pullsIn(repo);
  const link = hostLink(useContext(PullHost));
  const read = useAsync(
    JSON.stringify(["pull-work-items", projectId, repo, number, head, expanded]),
    (signal) => api.workItems(projectId, number, signal),
    { enabled: expanded && !offline, fresh: true, refreshOn: (what) => what === "forges" },
  );
  const waited = useWaited(expanded && !offline && read.status === "loading");
  const data = read.data;
  const busy = saving !== null;
  const failure = problem ?? read.error;
  const stale = failure?.code === "pull_head_changed" || (data && head && data.head_sha !== head);
  const showPull = !problem || ["invalid_input", "git_failed"].includes(problem.code) || problem.status === 403;
  const editable = data?.can_edit && open && head && !stale && !failure && !offline && !!data.scope;
  const id = Number(draft);
  const valid = /^[1-9]\d*$/.test(draft) && id <= 2147483647;
  const duplicate = data?.items.some((item) => item.id === id);
  const refresh = () => {
    setProblem(null);
    void read.reloadNow();
  };
  const save = async (itemId: number, linked: boolean) => {
    if (!data || !editable || busy || read.refreshing || (linked && (!valid || duplicate))) return;
    const active = document.activeElement;
    const row = !linked ? rowRefs.current.get(itemId) : undefined;
    const hadFocus = !linked && (!active || active === document.body || active === document.documentElement || Boolean(row?.contains(active)));
    const idx = !linked ? data.items.findIndex((item) => item.id === itemId) : -1;
    const fallbackId = idx >= 0 ? (data.items[idx + 1]?.id ?? data.items[idx - 1]?.id ?? null) : null;
    setSaving(itemId);
    try {
      const updated = await api.setWorkItem(projectId, number, {
        id: itemId, linked, head_sha: data.head_sha, scope: data.scope,
      });
      if (updated.scope !== data.scope || updated.head_sha !== data.head_sha ||
        updated.items.some((item) => item.id === itemId) !== linked) {
        setProblem({ id: itemId, code: "unconfirmed", status: 0 });
        return;
      }
      if (hadFocus) pendingUnlinkRef.current = { removedId: itemId, fallbackId };
      read.setData(updated);
      if (linked) setDraft("");
    } catch (error) {
      const { code, status } = toFailure(error);
      setProblem({ id: itemId, code, status });
    } finally {
      setSaving(null);
    }
  };
  const visible = expanded && !offline && !failure && !stale ? data : null;
  useLayoutEffect(() => {
    const pending = pendingUnlinkRef.current;
    if (!pending || visible?.items.some((item) => item.id === pending.removedId)) return;
    pendingUnlinkRef.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    const fallbackRow = pending.fallbackId !== null ? rowRefs.current.get(pending.fallbackId) : undefined;
    const target =
      fallbackRow?.querySelector<HTMLElement>("button:not(:disabled), a[href]") ??
      inputRef.current ??
      toggleRef.current;
    target?.focus({ preventScroll: true });
  }, [visible]);
  const Chevron = expanded ? ChevronDown : ChevronRight;
  return (
    <section className="pull-card pull-work-items">
      <div className="pull-work-line">
        <button ref={toggleRef} type="button" aria-expanded={expanded} disabled={busy} onClick={() => { setProblem(null); setExpanded(!expanded); }}>
          <Chevron size={15} aria-hidden />Azure Boards{visible?.items.length ? ` · ${visible.items.length}` : ""}
        </button>
        {visible ? <IconButton label="Refresh work items" onClick={refresh} disabled={busy}><RefreshCw size={14} aria-hidden /></IconButton> : null}
      </div>
      {expanded && (offline ? <span className="muted">Reconnect to view work items.</span> : stale ? (
        <>
          <span role="alert">This pull request changed. Refresh it to review the latest commit.</span>
          <Button small onClick={refreshPull}>Refresh pull request</Button>
        </>
      ) : failure ? (
        <>
          <span role="alert">{failureMessage(failure)}</span>
          <div className="pull-form-actions">
            <Button small onClick={refresh}>Refresh work items</Button>
            {link && showPull ? <a href={link} target="_blank" rel="noreferrer">Open in Azure DevOps</a> : null}
          </div>
        </>
      ) : visible ? (
        <>
          {visible.items.length === 0 ? <span className="muted">No linked work items.</span> : null}
          {visible.items.map((item) => {
            const url = itemLink(item);
            const label = `#${item.id} ${item.title}`;
            return (
              <div
                key={item.id}
                ref={(node) => {
                  if (node) rowRefs.current.set(item.id, node);
                  else rowRefs.current.delete(item.id);
                }}
                className="pull-work-line"
              >
                <div>
                  {url ? <a href={url} target="_blank" rel="noreferrer">{label}</a> : label}
                  <div className="muted">{item.state}</div>
                </div>
                {editable ? <Button tone="quiet" small aria-label={`Unlink #${item.id}`} disabled={busy} busy={saving === item.id} onClick={() => void save(item.id, false)}>Unlink</Button> : null}
              </div>
            );
          })}
          {editable ? (
            <>
              <form className="pull-work-line" onSubmit={(event) => { event.preventDefault(); void save(id, true); }}>
                <input ref={inputRef} aria-label="Work item ID" placeholder="Work item ID" inputMode="numeric" value={draft} disabled={busy} onChange={(event) => setDraft(event.target.value.trim())} />
                <Button small type="submit" tone="primary" disabled={busy || !valid || duplicate} busy={saving === id && !duplicate}>Link</Button>
              </form>
              {draft && (!valid || duplicate) ? <span role="status" className="muted">{valid ? "Already linked." : "Enter a work item ID from 1 to 2147483647."}</span> : null}
            </>
          ) : <span className="muted">Work item links are read-only.</span>}
        </>
      ) : waited ? <div className="pull-linked-skel" aria-label="Loading work items" aria-busy="true"><span /><span /></div> : null)}
    </section>
  );
}
