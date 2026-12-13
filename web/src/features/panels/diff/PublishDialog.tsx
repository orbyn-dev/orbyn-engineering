import { useRef, useState } from "react";
import type { PublishProject, Thread } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, Field } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { api, publicationHosts } from "../api";

const HOSTS = { github: "GitHub", gitlab: "GitLab", azure: "Azure DevOps", forgejo: "Forgejo" };

function hostUrl(value: string, azure: boolean) {
  try {
    if (!/^https:\/\//i.test(value.trim()) || /[\\?#@]/.test(value)) return "";
    const url = new URL(value.trim());
    if (url.username || url.password || (azure && (url.host !== "dev.azure.com" || !/^\/[a-z0-9-]+\/?$/i.test(url.pathname)))) return "";
    return url.href.replace(/\/$/, "");
  } catch {
    return "";
  }
}

export function PublishDialog({ thread, onClose }: { thread: Thread; onClose(): void }) {
  const project = useWorkspace((state) => state.projects.data?.find((entry) => entry.id === thread.project_id));
  const [name, setName] = useState(project?.name ?? "");
  const [forge, setForge] = useState<keyof typeof HOSTS>("github");
  const [host, setHost] = useState("");
  const [projectName, setProjectName] = useState("");
  const [isPrivate, setPrivate] = useState(true);
  const [allowPublic, setAllowPublic] = useState(false);
  const [busy, setBusy] = useState(false);
  const sending = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const pushToast = useUi((state) => state.pushToast);
  const azure = forge === "azure";
  const forgejo = forge === "forgejo";
  const hosts = useAsync("publish-hosts:" + forge, publicationHosts, { fresh: true, enabled: azure || forgejo });
  const status = hosts.data?.find((entry) => entry.id === forge);
  const url = hostUrl(host, azure);
  const accounts = status?.accounts.filter((account) => account.endsWith(" @ " + url)) ?? [];
  const owner = url && accounts.length === 1 ? accounts[0]!.split(" @ ")[0] : undefined;
  const problem = !azure && !forgejo ? null
    : hosts.status === "loading" ? "Checking the host…"
    : hosts.status === "error" ? "Couldn’t check the host. Rescan in Settings → Source control."
    : !status?.enabled ? "Turn on " + HOSTS[forge] + " in Settings → Source control."
    : !status.signed_in ? status.problem ?? "Sign in to " + HOSTS[forge] + " and rescan in Settings → Source control."
    : forgejo && status.program !== "gt" ? "Install gt 2 or later and sign in to publish to Forgejo."
    : null;
  const valid = !!name.trim() && !problem && (!azure || (!!url && !!projectName.trim())) && (!forgejo || !!owner);
  const publish = async () => {
    if (!valid || sending.current) return;
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      const target: PublishProject = {
        name: name.trim(), private: azure ? !allowPublic : isPrivate,
        ...(forge === "github" ? {} : { forge }),
        ...(azure ? { host_url: url, project: projectName.trim() } : forgejo ? { host_url: url, owner } : {}),
      };
      await api.publishProject(thread.project_id, target);
      pushToast("Published");
      onClose();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
      sending.current = false;
    }
  };
  return (
    <Dialog title="Publish repository" onClose={onClose} busy={busy} footer={
      <>
        <Button onClick={onClose} disabled={busy}>Cancel</Button>
        <Button tone="primary" busy={busy} disabled={!valid} onClick={() => void publish()}>Publish</Button>
      </>
    }>
      <Field label="Host" hint={problem}>
        {(props) => <select {...props} value={forge} disabled={busy} onChange={(event) => {
          setForge(event.target.value as keyof typeof HOSTS);
          setHost(""); setProjectName(""); setAllowPublic(false); setPrivate(true); setError(null);
        }}>
          {Object.entries(HOSTS).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
        </select>}
      </Field>
      {azure || forgejo ? (
        <Field label={azure ? "Organization URL" : "Host URL"}
          hint={forgejo && !problem && owner ? "Publish as " + owner : undefined}
          error={host.trim() && !url ? (azure ? "Enter https://dev.azure.com/organization." : "Enter the HTTPS URL of your Forgejo host.")
            : forgejo && url && !problem && !owner ? "Sign in to this host with gt and rescan in Settings → Source control." : null}>
          {(props) => <input {...props} type="url" disabled={busy} value={host} placeholder={azure ? "https://dev.azure.com/organization" : "https://code.example.org"}
            onChange={(event) => { setHost(event.target.value); setAllowPublic(false); setError(null); }} />}
        </Field>
      ) : null}
      {azure ? <Field label="Project">
        {(props) => <input {...props} disabled={busy} value={projectName} onChange={(event) => {
          setProjectName(event.target.value); setAllowPublic(false); setError(null);
        }} />}
      </Field> : null}
      <Field label="Repository name" hint={azure ? "Visibility follows the Azure DevOps project." : undefined}>
        {(props) => <input {...props} disabled={busy} value={name} onChange={(event) => { setName(event.target.value); setError(null); }} />}
      </Field>
      <label className="check">
        <input type="checkbox" disabled={busy} checked={azure ? allowPublic : isPrivate}
          onChange={(event) => (azure ? setAllowPublic : setPrivate)(event.target.checked)} />
        <span>{azure ? "Allow publishing to a public project" : "Private"}</span>
      </label>
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
