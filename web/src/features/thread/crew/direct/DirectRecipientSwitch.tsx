/** The direct recipient choice: message this bot directly, or address the Chief about it. */
import { useRef, type KeyboardEvent } from "react";
import type { DirectRecipient } from "./directModel";

export function DirectRecipientSwitch({ recipient, botName, readOnly, onSelect }: {
  recipient: DirectRecipient;
  botName: string;
  readOnly: boolean;
  onSelect(recipient: DirectRecipient): void;
}) {
  const direct = useRef<HTMLButtonElement>(null);
  const chief = useRef<HTMLButtonElement>(null);
  function move(event: KeyboardEvent<HTMLDivElement>) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) return;
    event.preventDefault();
    event.stopPropagation();
    // With two radios, both directions wrap to the other recipient.
    const next = recipient === "direct" ? "chief" : "direct";
    onSelect(next);
    (next === "direct" ? direct : chief).current?.focus();
  }

  return (
    <div className="crew-recipient" role="radiogroup" aria-label="Recipient for this message" onKeyDown={move}>
      <span className="crew-recipient-label">Recipient</span>
      <button
        type="button"
        role="radio"
        ref={direct}
        tabIndex={recipient === "direct" ? 0 : -1}
        aria-checked={recipient === "direct"}
        className={"crew-recipient-option" + (recipient === "direct" ? " active" : "")}
        onClick={() => onSelect("direct")}
      >
        Message {botName} directly
      </button>
      <button
        type="button"
        role="radio"
        ref={chief}
        tabIndex={recipient === "chief" ? 0 : -1}
        aria-checked={recipient === "chief"}
        className={"crew-recipient-option" + (recipient === "chief" ? " active" : "")}
        onClick={() => onSelect("chief")}
      >
        Ask Chief about {botName}
      </button>
      {!readOnly && (
        <span className="crew-recipient-hint">
          {recipient === "direct"
            ? "The Chief won’t take a turn."
            : "Enter adds this to your Chief draft with a reference to " + botName + ". Review it before sending."}
        </span>
      )}
    </div>
  );
}
