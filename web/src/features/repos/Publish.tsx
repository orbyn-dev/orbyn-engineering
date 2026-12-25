import { Check } from "lucide-react";
import "../../styles/pages.css";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../api/client";
import { toFailure } from "../../lib/useAsync";
import { Field } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { NativeButton } from "../../ui/native";
import { publicationHosts, publishedUrl, publishPrimary, reposApi } from "./api";
import type { RepoRow } from "./contract";
import { usePublishDestination } from "./PublishDestination";
import { ConfirmFacts, Path } from "./Dialogs";
import { isPublishName, plain, PUBLISH_PROVIDERS } from "./model";

type Step = "provider" | "repository" | "done";
const STEP_LABEL: Record<Step, string> = { provider: "Step 1 of 3 · Provider", repository: "Step 2 of 3 · Repository", done: "Step 3 of 3 · Summary" };

/** Only step two writes. A linked checkout must carry an explicit, supported provider. */
export function PublishDialog({ projectId, repo, onClose, onDone, startAtRepository = false }: {
  projectId: string;
  repo: RepoRow;
  onClose(): void;
  onDone(): void /* the list reads again; the dialog stays for the summary */;
  /** Opens on the repository step with GitHub already chosen, for a project whose creation just offered to publish it. */
  startAtRepository?: boolean;
}) {
  const primary = repo.primary && projectId === repo.id;
  const [step, setStep] = useState<Step>(startAtRepository && primary ? "repository" : "provider");
  const [provider, setProvider] = useState<typeof PUBLISH_PROVIDERS[number]["id"] | null>(startAtRepository && primary ? "github" : null);
  const [name, setName] = useState("");
  const [visibility, setVisibility] = useState<"private" | "public">("private");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Older services may refuse publication. Do not silently switch providers. */
  const [planned, setPlanned] = useState<string | null>(null);
  const [result, setResult] = useState<{ name: string; host: string; url: string | null } | null>(null);
  const running = useRef(false);
  const marker = useRef<HTMLParagraphElement>(null);
  useLayoutEffect(() => {
    const dialog = marker.current?.closest("dialog");
    const selector = step === "provider" ? "input:enabled" : step === "repository" ? ".field input" : "[data-dialog-focus]";
    const selected = step === "provider" ? dialog?.querySelector<HTMLInputElement>("input:checked") : null;
    (selected ?? dialog?.querySelector<HTMLElement>(selector))?.focus();
  }, [step]);
  const ids = { provider: useId(), visibility: useId() };
  const scoped = provider === "azure" || provider === "forgejo";
  const destination = usePublishDestination(step === "repository" && provider ? provider : "github",
    publicationHosts, plain(repo.name), busy, () => setError(null));
  const host = PUBLISH_PROVIDERS.find((item) => item.id === provider)?.name ?? "";
  const valid = scoped ? !!destination.target && (primary || !!repo.branch) : primary && provider === "github" && isPublishName(name);

  const publish = async () => {
    if (running.current || !valid) return;
    running.current = true;
    setBusy(true);
    setError(null);
    setPlanned(null);
    try {
      const target = destination.target;
      if (target) {
        if (primary) await publishPrimary(projectId, target);
        else if (repo.branch) await reposApi().publish(projectId, repo.id, { ...target, expected_branch: repo.branch });
        else return;
        const url = await publishedUrl(projectId, repo.id, target);
        const owner = target.forge === "azure" ? target.project : target.owner;
        setResult({ name: owner + "/" + target.name, host, url });
      } else if (primary && provider === "github") {
        const sent = name.trim();
        const github = { forge: "github" as const, name: sent, private: visibility === "private" };
        await publishPrimary(projectId, github);
        setResult({ name: sent, host, url: await publishedUrl(projectId, repo.id, github) });
      } else return;
      setStep("done");
      onDone();
    } catch (failure) {
      if (failure instanceof ApiFailure && failure.code === "unsupported") setPlanned(failure.message);
      else setError(`Publish failed. ${toFailure(failure).message}`);
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  const footer = step === "provider" ? (
    <>
      <NativeButton onClick={onClose}>Cancel</NativeButton>
      <NativeButton variant="primary" disabled={provider === null} onClick={() => setStep("repository")}>Next</NativeButton>
    </>
  ) : step === "repository" ? (
    <>
      <NativeButton disabled={busy} onClick={() => { setError(null); setPlanned(null); destination.reset(); setStep("provider"); }}>Back</NativeButton>
      <NativeButton variant="primary" busy={busy} disabled={!valid || planned !== null} onClick={() => void publish()}>Publish</NativeButton>
    </>
  ) : <NativeButton variant="primary" data-dialog-focus onClick={onClose}>Done</NativeButton>;

  return (
    <Dialog title="Publish repository" showClose busy={busy} onClose={onClose} className="repos-dialog" footer={footer}>
      <p ref={marker} className="repos-step">{STEP_LABEL[step]}</p>
      {step === "provider" ? (
        <fieldset className="repos-providers" aria-labelledby={ids.provider}>
          <legend id={ids.provider} className="sr-only">Provider</legend>
          {PUBLISH_PROVIDERS.map((entry) => {
            const primaryOnly = !primary && (entry.id === "github" || entry.id === "gitlab");
            const ready = entry.ready && !primaryOnly;
            return (
              <label key={entry.id} className="repos-provider" data-ready={ready || undefined}>
                <input type="radio" name={ids.provider} disabled={!ready} checked={provider === entry.id} onChange={() => setProvider(entry.id)} />
                <span className="repos-provider-text"><b>{entry.name}</b><span className="field-hint">{primaryOnly ? "Primary repository only" : entry.line}</span></span>
                {ready || primaryOnly ? null : <span className="repos-provider-setup">Setup Required</span>}
              </label>
            );
          })}
        </fieldset>
      ) : null}
      {step === "repository" ? (
        <>
          {scoped ? (
            <>
              <b>{host}</b>
              {destination.problem ? <p className="field-hint" role="status">{destination.problem}</p> : null}
              {destination.fields}
              {!primary && !repo.branch ? <p role="status" className="field-hint">Check out a branch before publishing.</p> : null}
            </>
          ) : (
            <>
              <Field label="Repository" error={name !== "" && !isPublishName(name) ? "Use owner/name." : undefined}>
                {(field) => <input {...field} data-dialog-focus className="dialog-field" placeholder="owner/name" value={name} disabled={busy} spellCheck={false} onChange={(event) => setName(event.target.value)} />}
              </Field>
              <fieldset className="repos-visibility repos-visibility-cards" aria-labelledby={ids.visibility}>
                <legend id={ids.visibility}>Visibility</legend>
                {([["private", "Private", "Only invited people"], ["public", "Public", "Anyone on the web"]] as const).map(([value, label, line]) => (
                  <label key={value}>
                    <input type="radio" name={ids.visibility} disabled={busy} checked={visibility === value} onChange={() => setVisibility(value)} />
                    <span className="repos-provider-text"><b>{label}</b><span className="field-hint">{line}</span></span>
                  </label>
                ))}
              </fieldset>
            </>
          )}
          <ConfirmFacts facts={[{ label: "Folder", value: <Path path={repo.path} />, mono: true }, { label: "Branch pushed", value: plain(repo.branch ?? "Unknown"), mono: true }]} />
          {planned !== null ? <p className="field-hint" role="status">{plain(planned)}</p> : null}
          {error ? <p className="field-error" role="alert">{error}</p> : null}
        </>
      ) : null}
      {step === "done" && result ? (
        <div className="repos-published">
          <span className="repos-published-tick" aria-hidden><Check size={18} /></span>
          <b>Repository published</b>
          <p>{plain(repo.branch ?? "The branch")} is now live on {result.host}.</p>
          <ConfirmFacts facts={[{ label: "Repository", value: result.name, mono: true }]} />
          {result.url ? <a className="native-btn native-btn-secondary native-btn-md" href={result.url} target="_blank" rel="noopener noreferrer">Open on {result.host}</a> : null}
        </div>
      ) : null}
    </Dialog>
  );
}
