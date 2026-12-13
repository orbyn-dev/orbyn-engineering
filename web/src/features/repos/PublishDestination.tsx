import { useState } from "react";
import type { ForgeStatus } from "../../api/types";
import { useAsync } from "../../lib/useAsync";
import { Field } from "../../ui/controls";
import type { HostedPublish } from "./contract";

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

/** Both publish entry points bind consent and the CLI account to this exact destination. */
export function usePublishDestination(forge: keyof typeof HOSTS, load: (signal: AbortSignal) => Promise<ForgeStatus[]>,
  initialName: string, busy: boolean, clearError: () => void) {
  const [name, setName] = useState(initialName);
  const [host, setHost] = useState("");
  const [projectName, setProjectName] = useState("");
  const [isPrivate, setPrivate] = useState(true);
  const [allowPublic, setAllowPublic] = useState(false);
  const azure = forge === "azure";
  const forgejo = forge === "forgejo";
  const hosts = useAsync("publish-hosts:" + forge, load, { fresh: true, enabled: azure || forgejo });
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
  const reset = () => {
    setHost(""); setProjectName(""); setAllowPublic(false); setPrivate(true); clearError();
  };
  const clean = name.trim();
  const target: HostedPublish | null = !clean || problem || !url ? null
    : azure && projectName.trim() ? { forge: "azure", host_url: url, project: projectName.trim(), name: clean, private: !allowPublic }
    : forgejo && owner ? { forge: "forgejo", host_url: url, owner, name: clean, private: isPrivate } : null;
  const fields = (
    <>
      {azure || forgejo ? (
        <Field label={azure ? "Organization URL" : "Host URL"}
          hint={forgejo && !problem && owner ? "Publish as " + owner : undefined}
          error={host.trim() && !url ? (azure ? "Enter https://dev.azure.com/organization." : "Enter the HTTPS URL of your Forgejo host.")
            : forgejo && url && !problem && !owner ? "Sign in to this host with gt and rescan in Settings → Source control." : null}>
          {(props) => <input {...props} type="url" disabled={busy} value={host} placeholder={azure ? "https://dev.azure.com/organization" : "https://code.example.org"}
            onChange={(event) => { setHost(event.target.value); setAllowPublic(false); clearError(); }} />}
        </Field>
      ) : null}
      {azure ? <Field label="Project">
        {(props) => <input {...props} disabled={busy} value={projectName} onChange={(event) => {
          setProjectName(event.target.value); setAllowPublic(false); clearError();
        }} />}
      </Field> : null}
      <Field label="Repository name" hint={azure ? "Visibility follows the Azure DevOps project." : undefined}>
        {(props) => <input {...props} disabled={busy} value={name} onChange={(event) => { setName(event.target.value); clearError(); }} />}
      </Field>
      <label className="check">
        <input type="checkbox" disabled={busy} checked={azure ? allowPublic : isPrivate}
          onChange={(event) => (azure ? setAllowPublic : setPrivate)(event.target.checked)} />
        <span>{azure ? "Allow publishing to a public project" : "Private"}</span>
      </label>
    </>
  );
  return { target, fields, reset, problem, name: clean, isPrivate };
}
