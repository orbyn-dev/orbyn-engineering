import { useState } from "react";
import type { CreateMemoryInput } from "../../generated/CreateMemoryInput";
import type { MemoryScope } from "../../generated/MemoryScope";
import { toFailure } from "../../lib/useAsync";
import { Button, Field } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { Segmented } from "../../ui/Segmented";

export interface ProjectOption {
  id: string;
  name: string;
}

export function AddMemoryDialog({
  projects,
  defaultProjectId,
  onSave,
  onClose,
}: {
  projects: readonly ProjectOption[];
  defaultProjectId: string | null;
  onSave(input: CreateMemoryInput): Promise<void>;
  onClose(): void;
}) {
  const [title, setTitle] = useState("");
  const [lesson, setLesson] = useState("");
  const [why, setWhy] = useState("");
  const [scope, setScope] = useState<MemoryScope>(projects.length > 0 ? "project" : "personal");
  const [projectId, setProjectId] = useState<string>(defaultProjectId ?? projects[0]?.id ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (busy) return;
    if (!title.trim()) {
      setError("Give this memory a short title.");
      return;
    }
    if (!lesson.trim()) {
      setError("Write the lesson to remember.");
      return;
    }
    if (scope === "project" && !projectId) {
      setError("Choose a project or switch scope to Personal.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await onSave({
        title: title.trim(),
        lesson: lesson.trim(),
        why: why.trim() || null,
        scope,
        project_id: scope === "project" ? projectId : null,
      });
      onClose();
    } catch (failure) {
      setError(toFailure(failure).message);
      setBusy(false);
    }
  };

  return (
    <Dialog
      title="Add memory"
      onClose={onClose}
      busy={busy}
      className="mem-dialog"
      footer={
        <>
          <Button onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button type="submit" form="mem-add-form" tone="primary" busy={busy}>
            Save memory
          </Button>
        </>
      }
    >
      <form id="mem-add-form" className="mem-form" onSubmit={(event) => void submit(event)}>
        <Field label="Title">
          {(props) => (
            <input
              {...props}
              className="input"
              type="text"
              maxLength={200}
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              placeholder="Short summary of the lesson"
              data-dialog-focus
            />
          )}
        </Field>
        <Field label="Lesson">
          {(props) => (
            <textarea
              {...props}
              className="input mem-textarea"
              rows={3}
              maxLength={2000}
              value={lesson}
              onChange={(event) => setLesson(event.target.value)}
              placeholder="What agents should remember next time"
            />
          )}
        </Field>
        <Field label="Why (optional)">
          {(props) => (
            <textarea
              {...props}
              className="input mem-textarea"
              rows={2}
              maxLength={2000}
              value={why}
              onChange={(event) => setWhy(event.target.value)}
              placeholder="Context or consequence that makes this matter"
            />
          )}
        </Field>
        <div className="field">
          <span className="mem-field-label">Scope</span>
          <Segmented<MemoryScope>
            label="Memory scope"
            value={scope}
            options={[
              {
                value: "project",
                label: "This project",
                disabled: projects.length === 0,
                why: "Add a project first to save a project-scoped memory.",
              },
              { value: "personal", label: "Personal" },
            ]}
            onChange={setScope}
          />
        </div>
        {scope === "project" && projects.length > 0 ? (
          <Field label="Project">
            {(props) => (
              <select
                {...props}
                className="input"
                value={projectId}
                onChange={(event) => setProjectId(event.target.value)}
              >
                {projects.map((project) => (
                  <option key={project.id} value={project.id}>
                    {project.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        ) : null}
        {error ? (
          <p className="field-error" role="alert">
            {error}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}
