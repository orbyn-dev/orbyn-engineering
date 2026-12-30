/** The shared composer attach picker: one hidden file input and the plus button that opens it. */
import { Plus } from "lucide-react";
import type { RefObject } from "react";
import { IconButton } from "../../../../ui/controls";

export function AttachFilesButton({
  filePicker,
  onPick,
  label = "Attach files",
  disabled = false,
  disabledReason,
  accept,
}: {
  filePicker: RefObject<HTMLInputElement | null>;
  onPick(files: FileList | File[] | null): void;
  /** Visible name and aria-label; the main composer and direct composer both read "Attach files". */
  label?: string;
  disabled?: boolean;
  /** Shown as the control's title when disabled, so the refusal reason is never hidden. */
  disabledReason?: string | null;
  accept?: string;
}) {
  return (
    <>
      <input
        ref={filePicker}
        type="file"
        multiple
        hidden
        aria-label={label}
        accept={accept}
        disabled={disabled}
        onChange={(event) => {
          const files = Array.from(event.currentTarget.files ?? []);
          event.currentTarget.value = "";
          onPick(files);
        }}
      />
      <IconButton
        label={label}
        disabled={disabled}
        title={disabled ? disabledReason ?? label : undefined}
        onClick={() => filePicker.current?.click()}
      >
        <Plus size={16} aria-hidden />
      </IconButton>
    </>
  );
}
