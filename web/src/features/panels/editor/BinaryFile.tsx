import { FileText } from "lucide-react";
import { formatBytes } from "../../../lib/format";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { api } from "../api";
import { openInEditor } from "../files/openInEditor";
import { rawUrl } from "../../../product/media/media";
import { EditorEmpty } from "./EditorShell";

/**
 * editor-binary: no text editor for a file that is not text. It says so, gives the size and can reveal the file.
 * Images, PDFs, archives and documents never get here. Another repository's file is revealed, opened in an outside
 * editor and saved from its own repository: every call carries the `repo_id`.
 */
export function BinaryFile({ threadId, path, size, repoId }: { threadId: string; path: string; size: number; /** Another repository of a multi-repository thread; absent is the thread's own checkout. */ repoId?: string }) {
  const editors = useAsync("editors", (signal) => api.editors(signal));
  const manager = (editors.data ?? []).find((one) => one.file_manager);
  const name = path.split("/").at(-1) ?? path;
  const reveal = async () => {
    if (!manager) return;
    try {
      await api.openInEditor(threadId, { path, editor: manager.id, ...(repoId === undefined ? {} : { repo_id: repoId }) });
    } catch (failure) {
      useUi.getState().pushToast(`Couldn't open it. ${toFailure(failure).message}`);
    }
  };
  return (
    <EditorEmpty
      path={path}
      icon={<FileText size={22} aria-hidden />}
      title="Can’t show this file"
      actions={
        <>
          {manager ? (
            <Button tone="quiet" onClick={() => void reveal()}>
              Reveal in {manager.name}
            </Button>
          ) : null}
          <Button tone="quiet" onClick={() => void openInEditor(threadId, path, null, repoId)}>
            Open in External Editor
          </Button>
          <a className="btn btn-quiet" href={rawUrl(threadId, path, true, repoId)} download>
            Save file
          </a>
        </>
      }
    >
      {name} is a binary file ({formatBytes(size)}). Images, PDFs and archives preview in the file tab; this type has no preview.
    </EditorEmpty>
  );
}
