/** The quoted reply attached to one bot's direct draft: author · role · time, excerpt, and Remove quote. */
import { quoteChipExcerpt, quoteChipHeader } from "./directQuote";
import type { DirectQuote } from "./directStore";

export function DirectQuoteChip({ quote, onRemove }: { quote: DirectQuote; onRemove: () => void }) {
  return (
    <div className="quote-chip crew-direct-quote" role="group" aria-label={"Quoted reply from " + quote.authorName}>
      <div>
        <b>{quoteChipHeader(quote)}</b>
        <small>{quoteChipExcerpt(quote)}</small>
      </div>
      <button type="button" aria-label="Remove quote" title="Remove quote" onClick={onRemove}>
        ×
      </button>
    </div>
  );
}
