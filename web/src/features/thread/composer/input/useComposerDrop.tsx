import { useState, type DragEvent } from "react";
import { draggedRepository, FILE_MENTION_REPO_TYPE, FILE_MENTION_TYPE } from "../../../../product/composer/skillMention";
import { TranscriptShelf } from "../transcripts/TranscriptShelf";
import { transcriptsApi, willBeTranscript } from "../transcripts/transcriptDrop";
import { useTranscripts } from "../transcripts/useTranscripts";

/**
 * Files dragged over and dropped on the composer box: a file mention from the file tree, transcripts (B43, the real attach route)
 * and every other file, which goes to `upload`. `boxProps` goes on the box, `layer` inside it; `take` is for files dropped
 * elsewhere in the window.
 */
export function useComposerDrop(thread: { id: string }, upload: (files: File[]) => void, mention: (name: string) => void) {
  const transcripts = useTranscripts(thread);
  const [dragging, setDragging] = useState(false);
  /** What a drop will do, said over the box. */
  const [line, setLine] = useState<string | null>(null);
  const end = () => {
    setDragging(false);
    setLine(null);
  };
  const take = (files: File[]) => {
    const rest = transcripts.take(files);
    if (rest.length > 0) upload(rest);
  };
  return {
    transcripts,
    /** Files for this box, however they got here: transcripts become transcripts, the rest goes to `upload`. */
    take,
    boxProps: {
      "data-dragging": dragging || undefined,
      onDragOver(event: DragEvent) {
        event.preventDefault();
        setDragging(true);
        if (transcriptsApi() && Array.from(event.dataTransfer.types).includes("Files")) {
          setLine(willBeTranscript(event.dataTransfer.items) ? "Drop to add this thread’s transcript" : "Drop to add the file");
        }
      },
      onDragLeave: end,
      onDrop(event: DragEvent) {
        event.preventDefault();
        end();
        const mentioned = event.dataTransfer.getData(FILE_MENTION_TYPE);
        if (mentioned) {
          // Another repository's worktree is `<task folder>/<name>` (docs/multi-repo.md), so its mention is the path from the
          // thread's folder and names the file from the right repository.
          const repository = draggedRepository(event.dataTransfer.getData(FILE_MENTION_REPO_TYPE));
          return mention(repository === null ? mentioned : `${repository.repoName}/${mentioned}`);
        }
        if (event.dataTransfer.files.length === 0) return;
        take([...event.dataTransfer.files]);
      },
    },
    layer: (
      <>
        <TranscriptShelf
          entries={transcripts.entries}
          remove={transcripts.remove}
          addAsFile={(entry) => {
            upload([entry.file]);
            transcripts.remove(entry.key);
          }}
        />
        {line ? (
          <div className="composer-drop" role="status">
            {line}
          </div>
        ) : null}
      </>
    ),
  };
}
