import { useRef, useState } from "react";
import type { PublishProject, Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, Field } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";
import { usePublishDestination } from "../../repos";
import { api, publicationHosts } from "../api";

const HOSTS = { github: "GitHub", gitlab: "GitLab", azure: "Azure DevOps", forgejo: "Forgejo" };

export function PublishDialog({ thread, onClose }: { thread: Thread; onClose(): void }) {
  const project = useWorkspace((state) => state.projects.data?.find((entry) => entry.id === thread.project_id));
  const [forge, setForge] = useState<keyof typeof HOSTS>("github");
  const [busy, setBusy] = useState(false);
  const sending = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const pushToast = useUi((state) => state.pushToast);
  const destination = usePublishDestination(forge, publicationHosts, project?.name ?? "", busy, () => setError(null));
  const valid = forge === "azure" || forge === "forgejo" ? !!destination.target : !!destination.name;
  const publish = async () => {
    if (!valid || sending.current) return;
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      const target: PublishProject = destination.target ?? {
        name: destination.name, private: destination.isPrivate, ...(forge === "github" ? {} : { forge }),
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
      <Field label="Host" hint={destination.problem}>
        {(props) => (
          <NativeSelect
            {...props}
            value={forge}
            disabled={busy}
            options={Object.entries(HOSTS).map(([value, label]) => ({ value, label }))}
            onChange={(value) => {
              setForge(value as keyof typeof HOSTS);
              destination.reset();
            }}
          />
        )}
      </Field>
      {destination.fields}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
