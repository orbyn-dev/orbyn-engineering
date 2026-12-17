/** Focuses a bot's direct composer after an explicit quote click; never on load or from a background refresh. */
import { useEffect, type RefObject } from "react";
import type { DirectRecipient } from "./directModel";

export function useDirectQuoteFocus(
  focusRequest: number,
  field: RefObject<HTMLTextAreaElement | null>,
  setRecipient: (recipient: DirectRecipient) => void,
): void {
  useEffect(() => {
    if (focusRequest <= 0) return;
    setRecipient("direct");
    field.current?.focus();
    field.current?.scrollIntoView({ block: "nearest" });
  }, [focusRequest, field, setRecipient]);
}
