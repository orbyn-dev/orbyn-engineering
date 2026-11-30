import { Check } from "lucide-react";
import { useId, useRef, useState } from "react";
import { ApiFailure } from "../../api/client";
import { toFailure } from "../../lib/useAsync";
import { Button, Field, Pill } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { reposApi } from "./api";
import type { RepoRow } from "./contract";
import { ConfirmFacts, Path } from "./Dialogs";
import { isPublishName, plain, PUBLISH_PROVIDERS } from "./model";

type Step = "provider" | "repository" | "done";
const STEP_LABEL: Record<Step, string> = { provider: "Step 1 of 3 · Provider", repository: "Step 2 of 3 · Repository", done: "Step 3 of 3 · Summary" };

/**
 * Publish, in three steps: where to host it, which repository to create, then the summary. Only the second step writes, and one
 * click on Publish is one write: the ref refuses a second click before the first renders and `busy` blocks Escape, Back and the
 * button while it runs. The write sends the name and the visibility only (`PublishInput` in docs/multi-repo.md); the provider step is the page's own and sends nothing. A failure stays on the second step and says why. The repository name is the person's text: it is checked
 * before it is sent and drawn only as text; the link to the host is built from the checked name, never taken from the service.
 */
export function PublishDialog({ projectId, repo, onClose, onDone, startAtRepository = false }: {
  projectId: string;
  repo: RepoRow;
  onClose(): void;
  onDone(): void /* the list reads again; the dialog stays for the summary */;
  /** Opens on the repository step with GitHub already chosen, for a project whose creation just offered to publish it. */
  startAtRepository?: boolean;
}) {
  const [step, setStep] = useState<Step>(startAtRepository ? "repository" : "provider");
  const [provider, setProvider] = useState<string | null>(startAtRepository ? "github" : null);
  const [name, setName] = useState(`orbyn-dev/${plain(repo.name)}`);
  const [visibility, setVisibility] = useState<"private" | "public">("private");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The service's own words when it answers `422 unsupported`: publishing is not built yet. Not a failure and never a success. */
  const [planned, setPlanned] = useState<string | null>(null);
  const [result, setResult] = useState<{ name: string } | null>(null);
  const running = useRef(false);
  const ids = { provider: useId(), visibility: useId() };
  const valid = isPublishName(name);

  const publish = async () => {
    if (running.current || !valid) return;
    running.current = true;
    setBusy(true);
    setError(null);
    setPlanned(null);
    try {
      const sent = name.trim();
      await reposApi().publish(projectId, repo.id, { name: sent, visibility });
      setResult({ name: sent });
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
      <Button onClick={onClose}>Cancel</Button>
      <Button tone="primary" disabled={provider === null} onClick={() => setStep("repository")}>Next</Button>
    </>
  ) : step === "repository" ? (
    <>
      <Button disabled={busy} onClick={() => { setError(null); setPlanned(null); setStep("provider"); }}>Back</Button>
      <Button tone="primary" busy={busy} disabled={!valid || planned !== null} onClick={() => void publish()}>Publish</Button>
    </>
  ) : <Button tone="primary" data-dialog-focus onClick={onClose}>Done</Button>;

  return (
    <Dialog title="Publish repository" busy={busy} onClose={onClose} className="repos-dialog" footer={footer}>
      {step !== "done" ? <p className="field-hint">Pick where to host it, then point us at a repo to push to.</p> : null}
      <p className="repos-step">{STEP_LABEL[step]}</p>
      {step === "provider" ? (
        <fieldset className="repos-providers" aria-labelledby={ids.provider}>
          <legend id={ids.provider} className="sr-only">Provider</legend>
          {PUBLISH_PROVIDERS.map((entry) => (
            <label key={entry.id} className="repos-provider" data-ready={entry.ready || undefined}>
              <input type="radio" name={ids.provider} disabled={!entry.ready} checked={provider === entry.id} onChange={() => setProvider(entry.id)} />
              <span className="repos-provider-text"><b>{entry.name}</b><span className="field-hint">{entry.line}</span></span>
              {entry.ready ? null : <span className="repos-provider-setup">Setup Required</span>}
            </label>
          ))}
        </fieldset>
      ) : null}
      {step === "repository" ? (
        <>
          <Field label="Repository" error={name !== "" && !isPublishName(name) ? "Use owner/name." : undefined}>
            {(field) => <input {...field} data-dialog-focus className="dialog-field" value={name} spellCheck={false} onChange={(event) => setName(event.target.value)} />}
          </Field>
          <fieldset className="repos-visibility repos-visibility-cards" aria-labelledby={ids.visibility}>
            <legend id={ids.visibility}>Visibility</legend>
            {([["private", "Private", "Only invited people"], ["public", "Public", "Anyone on the web"]] as const).map(([value, label, line]) => (
              <label key={value}>
                <input type="radio" name={ids.visibility} checked={visibility === value} onChange={() => setVisibility(value)} />
                <span className="repos-provider-text"><b>{label}</b><span className="field-hint">{line}</span></span>
              </label>
            ))}
          </fieldset>
          <ConfirmFacts facts={[{ label: "Folder", value: <Path path={repo.path} />, mono: true }, { label: "Branch pushed", value: plain(repo.branch ?? "Unknown"), mono: true }]} />
          {planned !== null ? <p className="field-hint" role="status"><Pill tone="info">Planned</Pill> {plain(planned)}</p> : null}
          {error ? <p className="field-error" role="alert">{error}</p> : null}
        </>
      ) : null}
      {step === "done" && result ? (
        <div className="repos-published">
          <span className="repos-published-tick" aria-hidden><Check size={18} /></span>
          <b>Repository published</b>
          <p>{plain(repo.branch ?? "The branch")} is now live on GitHub.</p>
          <ConfirmFacts facts={[{ label: "Repository", value: result.name, mono: true }]} />
          <a className="btn btn-secondary" href={`https://github.com/${result.name}`} target="_blank" rel="noopener noreferrer">Open on GitHub</a>
        </div>
      ) : null}
    </Dialog>
  );
}
