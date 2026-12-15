import type { Thread } from "../../../../api/types";
import { NativeSelect } from "../../../../ui/native";
import { CODE_LANGUAGES, openFenceAt, setFenceLanguage } from "./composerCodeBlock";

/** The language picker over an open fenced block in the draft. */
export function CodeBar({
  thread,
  draft,
  fence,
  setDraft,
}: {
  thread: Thread;
  draft: string;
  fence: NonNullable<ReturnType<typeof openFenceAt>>;
  setDraft(threadId: string, text: string): void;
}) {
  return (
    <div className="composer-codebar">
      <span>Code block</span>
      <NativeSelect
        ariaLabel="Code block language"
        value={fence.language}
        options={[
          ...CODE_LANGUAGES.map((language) => ({ value: language, label: language || "Plain text" })),
          ...((CODE_LANGUAGES as readonly string[]).includes(fence.language)
            ? []
            : [{ value: fence.language, label: fence.language }]),
        ]}
        onChange={(value) => setDraft(thread.id, setFenceLanguage(draft, fence, value))}
      />
    </div>
  );
}
