import { useEffect, useRef, useState } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import type { Project } from "../../../api/types";
import type { ForgeHostAccount } from "../../../generated/ForgeHostAccount";
import type { ForgeIdentityStatus } from "../../../generated/ForgeIdentityStatus";
import type { RepositoryForgeAccess } from "../../../generated/RepositoryForgeAccess";
import type { ResolvedForgeIdentity } from "../../../generated/ResolvedForgeIdentity";
import { AWAKE, topics } from "../../../lib/dataRefresh";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { reposApi } from "../../repos";
import { checkRepositoryAccess, forgeIdentityEndpoints, setRepositoryForge } from "../api";
import { settingsLabel } from "../settingsSearch";
import "../../../product/ui/forge-identity/forgeIdentityBanner.css";
import "./forge-identity/forgeIdentityRules.css";
import "./repositoryAccess.css";

const IDENTITY_STATUS_LABELS: Record<ForgeIdentityStatus, string> = {
  ready: "Ready",
  missing_mapping: "Missing mapping",
  account_unavailable: "Account unavailable",
  remote_changed: "Remote changed",
  unsupported_transport: "Unsupported transport",
};

type Folder = Pick<Project, "id" | "name" | "trusted" | "is_git">;
type Props = {
  project?: Folder;
  projects?: Folder[];
  onSelectProject?(id: string): void;
  offline: boolean;
  scanning: boolean;
  forgejoOff?: boolean;
  forgeAccounts?: ForgeHostAccount[];
  rulesVersion?: number;
  onRulesChanged?: () => void;
};

/** Host sign-in is machine-wide. This check belongs to the selected project/checkout. */
export function RepositoryAccess({ project, projects, onSelectProject, offline, scanning, forgejoOff = false, forgeAccounts, rulesVersion = 0, onRulesChanged }: Props) {
  if (!project) return null;
  const title = settingsLabel("source-control-repository-access");
  return (
    <section id="source-control-repository-access" tabIndex={-1} aria-label={title}>
      <div className="set-hosts-head"><b>{title}</b></div>
      <div className="set-repo-access">
        {projects && projects.length > 1 && onSelectProject ? (
          <div>
            <label>Project
              <NativeSelect
                ariaLabel="Project"
                value={project.id}
                options={projects.map((item) => ({ value: item.id, label: item.name }))}
                onChange={onSelectProject}
              />
            </label>
          </div>
        ) : null}
        {!canSendPersonKey() ? <div>Open the desktop app to check repository access.</div>
          : offline ? <div>Reconnect to check repository access.</div>
          : !project.trusted ? <div>Trust this project before checking repository access.</div>
          : scanning ? <div role="status">Checking source control…</div>
          : <RepositoryPicker key={project.id} project={project} forgejoOff={forgejoOff} forgeAccounts={forgeAccounts} rulesVersion={rulesVersion} onRulesChanged={onRulesChanged} />}
      </div>
    </section>
  );
}

function RepositoryPicker({ project, forgejoOff, forgeAccounts, rulesVersion, onRulesChanged }: { project: Folder; forgejoOff: boolean; forgeAccounts?: ForgeHostAccount[]; rulesVersion: number; onRulesChanged?: () => void }) {
  const repos = useAsync(`settings-repositories:${project.id}`, (signal) => reposApi().list(project.id, signal),
    { refreshOn: topics(AWAKE, "projects") });
  if (repos.status === "loading") return <div role="status">Loading repositories…</div>;
  if (repos.status === "error") return (
    <div><span role="alert">{repos.error.message}</span><NativeButton size="sm" onClick={repos.reload}>Retry</NativeButton></div>
  );
  const folders = repos.data?.repositories.length ? repos.data.repositories : [project];
  // A folder can disappear, move or lose trust while Settings is open. Invalidate the
  // checked origin before offering any action for the replacement list.
  const identity = JSON.stringify([forgejoOff, folders.map((folder) => [folder.id, folder.trusted, folder.is_git, "path" in folder && folder.path])]);
  return <AccessCheck key={identity} projectId={project.id} folders={folders} forgejoOff={forgejoOff} forgeAccounts={forgeAccounts} rulesVersion={rulesVersion} onRulesChanged={onRulesChanged} />;
}

function accountLine(result: RepositoryForgeAccess) {
  if (result.can_map && result.mapping === "auto" && result.forge === "github") return "Automatic detection";
  const host = ({ azure: "Azure DevOps", forgejo: "Forgejo", github: "GitHub", gitlab: "GitLab", bitbucket: "Bitbucket" } as Record<string, string>)[result.forge];
  return [host ?? result.forge, result.account ?? "Account unavailable"].join(" · ");
}

const UNAVAILABLE_PIN_VALUE = "__unavailable_pin__";

function RepositoryIdentityOverride({
  projectId,
  repoId,
  forgeAccounts,
  rulesVersion,
  onRulesChanged,
}: {
  projectId: string;
  repoId: string;
  forgeAccounts: ForgeHostAccount[];
  rulesVersion: number;
  onRulesChanged?: () => void;
}) {
  const [identity, setIdentity] = useState<ResolvedForgeIdentity | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setLoadError(null);
    setError(null);
    void forgeIdentityEndpoints
      .projectForgeIdentity(projectId, repoId, controller.signal)
      .then((resolved) => {
        if (!controller.signal.aborted) {
          setIdentity(resolved ?? null);
          setLoading(false);
        }
      })
      .catch((cause: unknown) => {
        if (!controller.signal.aborted) {
          setIdentity(null);
          setLoadError(toFailure(cause).message);
          setLoading(false);
        }
      });
    return () => controller.abort();
  }, [projectId, repoId, rulesVersion, attempt]);

  if (loading && !identity) {
    return <div className="fi-repo-identity-row" role="status">Checking account…</div>;
  }
  if (loadError && !identity) {
    return (
      <div className="fi-repo-identity-row">
        <span className="fi-rule-alert" role="alert">Couldn’t check account override. {loadError}</span>
        <div><NativeButton size="sm" onClick={() => setAttempt((n) => n + 1)}>Retry</NativeButton></div>
      </div>
    );
  }
  if (!identity) return null;

  const isPinned = identity.rule_scope === "repository";
  const hostAccounts = forgeAccounts.filter((entry) => entry.host === identity.host);
  const accountPool =
    hostAccounts.length > 0
      ? hostAccounts
      : identity.available_accounts.map((account) => ({ host: identity.host, account, active: false, available: true }));

  const options: NativeSelectOption[] = [
    {
      value: "",
      label: isPinned ? "Clear repository override (inherit)" : `Inherit (${identity.rule_label || "host default"})`,
    },
  ];
  const seen = new Set<string>();
  for (const entry of accountPool) {
    if (seen.has(entry.account)) continue;
    seen.add(entry.account);
    options.push({
      value: entry.account,
      label: entry.available ? `@${entry.account}` : `@${entry.account} (unavailable)`,
      disabled: !entry.available,
    });
  }
  if (isPinned && identity.account && !seen.has(identity.account)) {
    options.push({
      value: identity.account,
      label: `@${identity.account} (unavailable)`,
      disabled: true,
    });
  } else if (isPinned && !identity.account) {
    options.push({
      value: UNAVAILABLE_PIN_VALUE,
      label: "Pinned account (unavailable)",
      disabled: true,
    });
  }

  const selectedValue = isPinned ? (identity.account ?? UNAVAILABLE_PIN_VALUE) : "";

  const handleOverride = async (next: string) => {
    if (saving || next === UNAVAILABLE_PIN_VALUE) return;
    setSaving(true);
    setError(null);
    try {
      const updated = await forgeIdentityEndpoints.setProjectForgeIdentity(
        projectId,
        {
          account: next || null,
          ...(identity.origin_id ? { origin_id: identity.origin_id } : {}),
        },
        repoId,
      );
      setIdentity(updated);
      onRulesChanged?.();
    } catch (cause) {
      const failure = toFailure(cause);
      setError(failure.code === "settings_conflict" ? "The origin changed. Reload before saving." : failure.message);
    } finally {
      setSaving(false);
    }
  };

  const blocked = identity.status !== "ready";
  const statusLabel = IDENTITY_STATUS_LABELS[identity.status] ?? identity.status;

  return (
    <div className="fi-repo-identity-row" data-identity-status={blocked ? "blocked" : "ready"}>
      <div className="fi-repo-identity-head">
        <span>
          Account override · <code className="fi-rule-target">{identity.host}/{identity.repository}</code>
        </span>
        <span
          className={blocked ? "fi-pill fi-pill-blocked" : "fi-pill fi-pill-ready"}
          role={blocked ? "alert" : undefined}
          data-identity-status={blocked ? "blocked" : "ready"}
        >
          {statusLabel}
        </span>
      </div>
      <div className="fi-repo-identity-select">
        <NativeSelect
          ariaLabel={`Repository account override for ${identity.repository}`}
          value={selectedValue}
          disabled={saving}
          options={options}
          onChange={(val) => void handleOverride(val)}
        />
      </div>
      {error ? <p className="fi-rule-alert" role="alert">{error}</p> : null}
      {!error && identity.problem ? <p className="fi-rule-alert" role="alert">{identity.problem}</p> : null}
    </div>
  );
}

function AccessCheck({ projectId, folders, forgejoOff, forgeAccounts, rulesVersion, onRulesChanged }: {
  projectId: string; folders: Folder[]; forgejoOff: boolean; forgeAccounts?: ForgeHostAccount[]; rulesVersion: number; onRulesChanged?: () => void;
}) {
  const [selected, setSelected] = useState(projectId);
  const repo = folders.find((item) => item.id === selected) ?? folders[0]!;
  const [result, setResult] = useState<RepositoryForgeAccess | null>(null);
  const [busy, setBusy] = useState<"checking" | "saving" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const read = useRef<AbortController | null>(null);
  const check = useRef<HTMLButtonElement>(null);
  useEffect(() => () => read.current?.abort(), []);
  const blocked = !repo.trusted ? "Trust this repository before checking access."
    : !repo.is_git ? "Set up Git in this folder before checking access." : null;

  function pick(id: string) {
    read.current?.abort();
    setSelected(id);
    setResult(null);
    setError(null);
    setBusy(null);
  }

  async function run(previous?: RepositoryForgeAccess) {
    if (busy || blocked || (previous?.mapping === "auto" && forgejoOff)) return;
    setBusy(previous ? "saving" : "checking");
    setError(null);
    if (!previous) setResult(null);
    const controller = new AbortController();
    read.current = controller;
    try {
      const answer = previous
        ? await setRepositoryForge(projectId, repo.id, {
          mapping: previous.mapping === "forgejo" ? "auto" : "forgejo",
          origin_id: previous.origin_id,
        })
        : await checkRepositoryAccess(projectId, repo.id, controller.signal);
      if (!controller.signal.aborted) setResult(answer);
    } catch (cause) {
      if (controller.signal.aborted) return;
      const failure = toFailure(cause);
      setResult(null);
      setError(failure.code === "settings_conflict" ? "The origin changed. Check access again." : failure.message);
      if (previous) check.current?.focus();
    } finally {
      if (!controller.signal.aborted) setBusy(null);
    }
  }

  return (
    <>
      <div>
        {folders.length === 1 ? <span>{repo.name}</span> :
          <label>Repository
            <NativeSelect
              ariaLabel="Repository"
              value={repo.id}
              disabled={busy === "saving"}
              options={folders.map((folder) => ({ value: folder.id, label: folder.name }))}
              onChange={pick}
            />
          </label>}
        <NativeButton size="sm" ref={check} disabled={!!blocked} aria-disabled={busy ? true : undefined} onClick={() => void run()}>Check access</NativeButton>
      </div>
      {blocked || error ? <div role={error ? "alert" : "status"}>{blocked ?? error}</div> : null}
      {busy || result ? <div role="status">
        {busy ? (busy === "saving" ? "Saving…" : "Checking access…") : result ? (
          <div className="set-repo-result">
            <strong>{accountLine(result)}</strong>
            <span>{result.host}/{result.repository}</span>
            {result.problem ?? (result.readable ? "Read access verified" : "Couldn’t verify read access.")}
          </div>
        ) : null}
      </div> : null}
      {result?.can_map ? <div>
        <div>Host for this origin<span>{result.mapping === "forgejo" ? "Forgejo" : "Automatic"} · This machine only</span></div>
        <NativeButton size="sm" disabled={forgejoOff && result.mapping === "auto"} aria-disabled={busy ? true : undefined} onClick={() => void run(result)}>
          {result.mapping === "forgejo" ? "Use automatic detection" : "Use Forgejo"}
        </NativeButton>
      </div> : null}
      {!blocked && forgeAccounts !== undefined ? (
        <RepositoryIdentityOverride
          key={`${projectId}:${repo.id}`}
          projectId={projectId}
          repoId={repo.id}
          forgeAccounts={forgeAccounts}
          rulesVersion={rulesVersion}
          onRulesChanged={onRulesChanged}
        />
      ) : null}
    </>
  );
}
