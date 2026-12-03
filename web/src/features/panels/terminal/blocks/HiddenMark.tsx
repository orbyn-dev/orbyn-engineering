import { EyeOff } from "lucide-react";
import { hiddenValues, hiddenValuesWords, hiddenWords } from "../../../../product/composer/hiddenValues";

/**
 * The muted line under a finished expanded block's output: the service's count of hidden values and the EyeOff icon, drawn only
 * when the count is 1 or more. It is a plain label: no button, menu or tab stop.
 */
export function HiddenMark({ count }: { count: number | undefined }) {
  const shown = hiddenValues(count);
  if (shown === null) return null;
  return (
    <div className="cb-hidden">
      <EyeOff size={12} aria-hidden />
      <span>{hiddenValuesWords(shown)}</span>
    </div>
  );
}

/**
 * The hidden count after the time in a collapsed or running block's header. The span carries the full words for assistive tech;
 * it is text, updates in place and is never announced as a live region.
 */
export function HiddenMeta({ count }: { count: number | undefined }) {
  const shown = hiddenValues(count);
  if (shown === null) return null;
  return (
    <>
      <span aria-hidden> · </span>
      <span className="cb-hidden-meta" aria-label={hiddenValuesWords(shown)}>
        {hiddenWords(shown)}
      </span>
    </>
  );
}
