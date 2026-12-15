import { useState } from "react";
import type { CreateMemoryInput } from "../../generated/CreateMemoryInput";
import type { MemoryScope } from "../../generated/MemoryScope";
import { toFailure } from "../../lib/useAsync";
import { Field } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, NativeSelect } from "../../ui/native";
import { Segmented } from "../../ui/Segmented";

export interface ProjectOption {
  id: string;
  name: string;
}

export function AddMemoryDialog({
  projects,
  defaultProjectId,
  defaultScope,
  messageText,
  unavailable = false,
  onSave,
  onClose,
}: {
  projects: readonly ProjectOption[];
  defaultProjectId: string | null;
  defaultScope?: MemoryScope;
  messageText?: string;
  unavailable?: boolean;
  onSave(input: CreateMemoryInput): Promise<void>;
  onClose(): void;
}) {
  const [title, setTitle] = useState("");
  const fromMessage = messageText !== undefined;
  const [lesson, setLesson] = useState(messageText ?? "");
  const [why, setWhy] = useState("");
  const [scope, setScope] = useState<MemoryScope>(defaultScope ?? (projects.length > 0 ? "project" : "personal"));
  const [projectId, setProjectId] = useState<string>(defaultProjectId ?? projects[0]?.id ?? "");
  const destination = projects.find((project) => project.id === projectId);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // The store counts trimmed Unicode scalar values, not UTF-16 code units.
  const limit = [...title.trim()].length > 200 ? "Keep the title within 200 characters."
    : [...lesson.trim()].length > 2000 ? "Keep the lesson within 2,000 characters."
    : [...why.trim()].length > 2000 ? "Keep the reason within 2,000 characters." : null;

  const submit = async () => {
    if (busy || limit || unavailable) return;
    if (!title.trim()) {
      setError("Give this memory a short title.");
      return;
    }
    if (!lesson.trim()) {
      setError("Write the lesson to remember.");
      return;
    }
    if (scope === "project" && !destination) {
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
      const problem = toFailure(failure);
      setError(!fromMessage ? problem.message : problem.code === "secret_refused"
        ? "Not saved: this looks like it holds a secret. Edit it and save again."
        : "Couldn’t save memory. Check the details and try again.");
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={fromMessage ? "Save as memory" : "Add memory"}
      onClose={onClose}
      busy={busy}
      className="mem-dialog"
      footer={
        <>
          <NativeButton variant="secondary" onClick={onClose} disabled={busy}>
            Cancel
          </NativeButton>
          <NativeButton variant="primary" busy={busy} disabled={unavailable || (scope === "project" && !destination) || !!limit || (fromMessage && (!title.trim() || !lesson.trim()))}
            type={fromMessage ? "button" : "submit"} form={fromMessage ? undefined : "mem-add-form"}
            onClick={fromMessage ? () => void submit() : undefined}>
            Save memory
          </NativeButton>
        </>
      }
    >
      <form id={fromMessage ? undefined : "mem-add-form"} autoComplete="off" onSubmit={(event) => {
        event.preventDefault();
        if (!fromMessage) void submit();
      }}>
        <fieldset className="mem-form" disabled={busy}>
          {fromMessage && <p className="field-hint">Review the message text before saving. Attachments are excluded.</p>}
          <Field label="Title">
            {(props) => (
              <input
                {...props}
                type="text"
                autoComplete="off"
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
                className="mem-textarea"
                rows={3}
                autoComplete="off"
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
                className="mem-textarea"
                rows={2}
                autoComplete="off"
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
          {!fromMessage && scope === "project" && projects.length > 0 ? (
            <Field label="Project">
              {(props) => (
                <NativeSelect
                  id={props.id}
                  ariaLabel="Project"
                  value={projectId}
                  onChange={setProjectId}
                  options={projects.map((project) => ({ value: project.id, label: project.name }))}
                />
              )}
            </Field>
          ) : null}
          <p className="field-hint">
            {scope === "personal" ? "Personal memory is available across projects."
              : destination ? `Only available in ${destination.name}.` : "Project unavailable. Choose a project or switch to Personal."}
          </p>
          {unavailable && <p role="status">Saving is unavailable until the connection and project are confirmed.</p>}
          {limit || error ? (
            <p className="field-error" role="alert">
              {limit ?? error}
            </p>
          ) : null}
        </fieldset>
      </form>
    </Dialog>
  );
}
