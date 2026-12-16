/** The direct recipient choice: message this bot directly, or address the Chief about it. */
import type { DirectRecipient } from "./directModel";

export function DirectRecipientSwitch({ recipient, botName, onSelect }: {
  recipient: DirectRecipient;
  botName: string;
  onSelect(recipient: DirectRecipient): void;
}) {
  return (
    <div className="crew-recipient" role="radiogroup" aria-label={"Recipient for this message"}>
      <span className="crew-recipient-label">Recipient</span>
      <button
        type="button"
        role="radio"
        aria-checked={recipient === "direct"}
        className={"crew-recipient-option" + (recipient === "direct" ? " active" : "")}
        onClick={() => onSelect("direct")}
      >
        Message {botName} directly
      </button>
      <button
        type="button"
        role="radio"
        aria-checked={recipient === "chief"}
        className={"crew-recipient-option" + (recipient === "chief" ? " active" : "")}
        onClick={() => onSelect("chief")}
      >
        Ask Chief about {botName}
      </button>
      <span className="crew-recipient-hint">
        {recipient === "direct"
          ? "Sends once to " + botName + "; no Chief turn."
          : "Goes to Chief of Staff with " + botName + "'s context."}
      </span>
    </div>
  );
}
